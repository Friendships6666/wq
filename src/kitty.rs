use crate::config::{Config, CursorStyle, WallpaperMode};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};
use std::io::{self, Write};
use std::os::unix::io::AsRawFd;

const KITTY_IMAGE_ID: u32 = 1;
const CHUNK_SIZE: usize = 4096;

#[derive(Debug, Clone, Copy)]
pub struct TerminalGeometry {
    pub cols: u16,
    pub rows: u16,
    pub width_px: u32,
    pub height_px: u32,
}

pub fn query_terminal_geometry() -> TerminalGeometry {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    let fd = io::stdout().as_raw_fd();
    let res = unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) };

    let (cols, rows, mut width_px, mut height_px) = if res == 0 && ws.ws_col > 0 && ws.ws_row > 0 {
        (
            ws.ws_col,
            ws.ws_row,
            ws.ws_xpixel as u32,
            ws.ws_ypixel as u32,
        )
    } else {
        let (c, r) = crossterm::terminal::size().unwrap_or((80, 24));
        (c, r, 0, 0)
    };

    if width_px == 0 || height_px == 0 {
        width_px = (cols as u32) * 10;
        height_px = (rows as u32) * 20;
    }

    TerminalGeometry {
        cols,
        rows,
        width_px,
        height_px,
    }
}

pub fn enter_terminal(cursor_style: CursorStyle) -> io::Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(
        stdout,
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste,
    )?;

    // Enable Kitty keyboard protocol (Ghostty & Kitty). Ignore error on unsupported terminals.
    let _ = execute!(
        stdout,
        PushKeyboardEnhancementFlags(
            KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
                | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
        )
    );

    set_cursor_style(cursor_style)?;
    stdout.flush()
}

pub fn leave_terminal() -> io::Result<()> {
    clear_wallpaper();
    let mut stdout = io::stdout();
    let _ = write!(stdout, "\x1b[0 q"); // Reset cursor shape
    let _ = execute!(stdout, PopKeyboardEnhancementFlags);
    let _ = execute!(
        stdout,
        DisableBracketedPaste,
        DisableMouseCapture,
        LeaveAlternateScreen
    );
    let _ = stdout.flush();
    disable_raw_mode()
}

pub fn set_cursor_style(style: CursorStyle) -> io::Result<()> {
    let code = match style {
        CursorStyle::Block => 2,
        CursorStyle::Underline => 4,
        CursorStyle::Bar => 6,
    };
    let mut stdout = io::stdout();
    write!(stdout, "\x1b[{} q", code)?;
    stdout.flush()
}

pub fn clear_wallpaper() {
    let mut stdout = io::stdout();
    let _ = write!(stdout, "\x1b_Ga=d,d=I,i={},q=2\x1b\\", KITTY_IMAGE_ID);
    let _ = stdout.flush();
}

pub struct WallpaperManager {
    source: Option<DynamicImage>,
    last_geometry: Option<(u32, u32, u16, u16)>,
}

impl WallpaperManager {
    pub fn load_from_config(config: &Config) -> Self {
        let source = config
            .expanded_wallpaper_path()
            .and_then(|p| image::open(p).ok());
        Self {
            source,
            last_geometry: None,
        }
    }

    pub fn has_wallpaper(&self) -> bool {
        self.source.is_some()
    }

    pub fn render_if_needed(&mut self, config: &Config, force: bool) {
        let Some(ref img) = self.source else {
            return;
        };

        let geom = query_terminal_geometry();
        let key = (geom.width_px, geom.height_px, geom.cols, geom.rows);
        if !force && self.last_geometry == Some(key) {
            return;
        }
        self.last_geometry = Some(key);

        let opacity = config.effective_wallpaper_opacity();
        let bg_rgb = config.bg_rgb();
        let transparent = config.background.transparent;

        let rgba = compose_wallpaper(
            img,
            geom.width_px,
            geom.height_px,
            config.wallpaper.mode,
            opacity,
            transparent,
            bg_rgb,
        );

        send_kitty_rgba(
            &rgba,
            geom.width_px,
            geom.height_px,
            geom.cols,
            geom.rows,
        );
    }
}

fn compose_wallpaper(
    img: &DynamicImage,
    target_w: u32,
    target_h: u32,
    mode: WallpaperMode,
    opacity: f32,
    transparent: bool,
    bg_rgb: [u8; 3],
) -> RgbaImage {
    let target_w = target_w.max(1);
    let target_h = target_h.max(1);
    let (src_w, src_h) = img.dimensions();

    let base_pixel = if transparent {
        Rgba([0, 0, 0, 0])
    } else {
        Rgba([bg_rgb[0], bg_rgb[1], bg_rgb[2], 255])
    };
    let mut canvas = RgbaImage::from_pixel(target_w, target_h, base_pixel);

    match mode {
        WallpaperMode::Stretch => {
            let resized = img.resize_exact(target_w, target_h, FilterType::Triangle);
            blit_with_opacity(&mut canvas, &resized.to_rgba8(), 0, 0, opacity, transparent, bg_rgb);
        }
        WallpaperMode::Cover => {
            let scale_x = target_w as f64 / src_w.max(1) as f64;
            let scale_y = target_h as f64 / src_h.max(1) as f64;
            let scale = scale_x.max(scale_y);
            let scaled_w = ((src_w as f64 * scale).round() as u32).max(target_w);
            let scaled_h = ((src_h as f64 * scale).round() as u32).max(target_h);
            let resized = img.resize_exact(scaled_w, scaled_h, FilterType::Triangle);
            let crop_x = (scaled_w.saturating_sub(target_w)) / 2;
            let crop_y = (scaled_h.saturating_sub(target_h)) / 2;
            let cropped = resized.crop_imm(crop_x, crop_y, target_w, target_h);
            blit_with_opacity(&mut canvas, &cropped.to_rgba8(), 0, 0, opacity, transparent, bg_rgb);
        }
        WallpaperMode::Contain => {
            let scale_x = target_w as f64 / src_w.max(1) as f64;
            let scale_y = target_h as f64 / src_h.max(1) as f64;
            let scale = scale_x.min(scale_y);
            let scaled_w = ((src_w as f64 * scale).round() as u32).max(1);
            let scaled_h = ((src_h as f64 * scale).round() as u32).max(1);
            let resized = img.resize_exact(scaled_w, scaled_h, FilterType::Triangle);
            let off_x = (target_w.saturating_sub(scaled_w)) / 2;
            let off_y = (target_h.saturating_sub(scaled_h)) / 2;
            blit_with_opacity(
                &mut canvas,
                &resized.to_rgba8(),
                off_x as i64,
                off_y as i64,
                opacity,
                transparent,
                bg_rgb,
            );
        }
        WallpaperMode::Center => {
            let rgba = img.to_rgba8();
            let off_x = (target_w as i64 - src_w as i64) / 2;
            let off_y = (target_h as i64 - src_h as i64) / 2;
            blit_with_opacity(&mut canvas, &rgba, off_x, off_y, opacity, transparent, bg_rgb);
        }
        WallpaperMode::Tile => {
            let rgba = img.to_rgba8();
            let mut y = 0u32;
            while y < target_h {
                let mut x = 0u32;
                while x < target_w {
                    blit_with_opacity(
                        &mut canvas,
                        &rgba,
                        x as i64,
                        y as i64,
                        opacity,
                        transparent,
                        bg_rgb,
                    );
                    x += src_w.max(1);
                }
                y += src_h.max(1);
            }
        }
    }

    canvas
}

fn blit_with_opacity(
    canvas: &mut RgbaImage,
    src: &RgbaImage,
    off_x: i64,
    off_y: i64,
    opacity: f32,
    transparent: bool,
    bg_rgb: [u8; 3],
) {
    let cw = canvas.width() as i64;
    let ch = canvas.height() as i64;
    let sw = src.width() as i64;
    let sh = src.height() as i64;

    let x_start = 0.max(-off_x);
    let y_start = 0.max(-off_y);
    let x_end = sw.min(cw - off_x);
    let y_end = sh.min(ch - off_y);

    for sy in y_start..y_end {
        let dy = (sy + off_y) as u32;
        for sx in x_start..x_end {
            let dx = (sx + off_x) as u32;
            let p = src.get_pixel(sx as u32, sy as u32);
            let src_a = (p[3] as f32 / 255.0) * opacity;

            if transparent {
                let a_u8 = (src_a * 255.0).round().clamp(0.0, 255.0) as u8;
                canvas.put_pixel(dx, dy, Rgba([p[0], p[1], p[2], a_u8]));
            } else {
                let inv = 1.0 - src_a;
                let r = (p[0] as f32 * src_a + bg_rgb[0] as f32 * inv).round() as u8;
                let g = (p[1] as f32 * src_a + bg_rgb[1] as f32 * inv).round() as u8;
                let b = (p[2] as f32 * src_a + bg_rgb[2] as f32 * inv).round() as u8;
                canvas.put_pixel(dx, dy, Rgba([r, g, b, 255]));
            }
        }
    }
}

fn send_kitty_rgba(img: &RgbaImage, width: u32, height: u32, cols: u16, rows: u16) {
    let mut stdout = io::stdout();
    // Delete previous placement and move cursor to top-left before placing
    let _ = write!(stdout, "\x1b_Ga=d,d=I,i={},q=2\x1b\\", KITTY_IMAGE_ID);
    let _ = write!(stdout, "\x1b[H");

    let encoded = BASE64.encode(img.as_raw());
    let bytes = encoded.as_bytes();
    let total = bytes.len();
    let mut offset = 0;
    let mut first = true;

    while offset < total {
        let end = (offset + CHUNK_SIZE).min(total);
        let more = if end < total { 1 } else { 0 };
        let chunk = std::str::from_utf8(&bytes[offset..end]).unwrap_or("");

        if first {
            let _ = write!(
                stdout,
                "\x1b_Ga=T,f=32,s={},v={},i={},p=1,c={},r={},z=-1,C=1,q=2,m={};{}\x1b\\",
                width, height, KITTY_IMAGE_ID, cols, rows, more, chunk
            );
            first = false;
        } else {
            let _ = write!(stdout, "\x1b_Gm={};{}\x1b\\", more, chunk);
        }
        offset = end;
    }
    let _ = stdout.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_wallpaper_respects_modes_and_transparency() {
        let src = DynamicImage::ImageRgba8(RgbaImage::from_pixel(10, 10, Rgba([200, 100, 50, 255])));

        let cover_opaque = compose_wallpaper(&src, 20, 10, WallpaperMode::Cover, 0.5, false, [0, 0, 0]);
        assert_eq!(cover_opaque.dimensions(), (20, 10));
        let p = cover_opaque.get_pixel(0, 0);
        assert_eq!(p[3], 255);
        assert_eq!(p[0], 100);

        let cover_trans = compose_wallpaper(&src, 20, 10, WallpaperMode::Contain, 0.5, true, [0, 0, 0]);
        assert_eq!(cover_trans.dimensions(), (20, 10));
        // Left margin is transparent when Contain leaves letterbox space
        assert_eq!(cover_trans.get_pixel(0, 0)[3], 0);
        // Center pixel has scaled alpha ~ 128
        let center = cover_trans.get_pixel(10, 5);
        assert!((center[3] as i32 - 128).abs() <= 1);
    }
}
