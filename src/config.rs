use ratatui::style::Color;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperMode {
    #[default]
    Cover,
    Contain,
    Stretch,
    Center,
    Tile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CursorStyle {
    #[default]
    Bar,
    Block,
    Underline,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorConfig {
    pub tab_size: usize,
    pub insert_spaces: bool,
    pub line_numbers: bool,
    pub scroll_margin: usize,
    pub cursor_style: CursorStyle,
    pub auto_indent: bool,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            tab_size: 4,
            insert_spaces: true,
            line_numbers: true,
            scroll_margin: 3,
            cursor_style: CursorStyle::Bar,
            auto_indent: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BackgroundConfig {
    /// If true, omit solid background fills so the terminal emulator's own
    /// background / wallpaper / compositor transparency shows through.
    pub transparent: bool,
    /// Solid background hex color when `transparent = false` and no wallpaper is set
    /// (also used as the backdrop behind semi-transparent wallpapers when `transparent = false`).
    pub color: String,
    /// Opacity for wallpaper overlay (0.0 = invisible, 1.0 = fully opaque).
    pub opacity: f32,
}

impl Default for BackgroundConfig {
    fn default() -> Self {
        Self {
            transparent: false,
            color: "#000000".to_string(),
            opacity: 1.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WallpaperConfig {
    /// Path to wallpaper image (PNG, JPEG, WebP, etc.). Supports `~/` expansion.
    pub path: Option<String>,
    /// Scaling mode: "cover", "contain", "stretch", "center", or "tile".
    pub mode: WallpaperMode,
    /// Optional wallpaper opacity override (0.0..=1.0). Falls back to `background.opacity`.
    pub opacity: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    pub foreground: String,
    pub line_number: String,
    pub active_line_number: String,
    pub selection_bg: String,
    pub current_line_bg: String,
    pub status_fg: String,
    pub status_bg: String,
    pub accent: String,
    pub border: String,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            foreground: "#E6EDF3".to_string(),
            line_number: "#5C6773".to_string(),
            active_line_number: "#C9D1D9".to_string(),
            selection_bg: "#264F78".to_string(),
            current_line_bg: "#161B22".to_string(),
            status_fg: "#C9D1D9".to_string(),
            status_bg: "#11151C".to_string(),
            accent: "#58A6FF".to_string(),
            border: "#30363D".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub editor: EditorConfig,
    pub background: BackgroundConfig,
    pub wallpaper: WallpaperConfig,
    pub theme: ThemeConfig,
}

impl Config {
    pub fn config_dir() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".wq")
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.toml")
    }

    pub fn load(custom_path: Option<&Path>) -> Self {
        let path = custom_path
            .map(PathBuf::from)
            .unwrap_or_else(Self::config_path);

        if !path.exists() {
            if custom_path.is_none() {
                let _ = Self::write_default_config(&path);
            }
            return Self::default();
        }

        match fs::read_to_string(&path) {
            Ok(content) => toml::from_str::<Config>(&content).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    fn write_default_config(path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let default_toml = r##"# wq configuration file (~/.wq/config.toml)

[editor]
tab_size = 4
insert_spaces = true
line_numbers = true
scroll_margin = 3
cursor_style = "bar" # "bar", "block", "underline"
auto_indent = true

[background]
# Set transparent = true to remove the solid black background and let your
# terminal emulator's background/wallpaper show through.
transparent = false
# Solid background color used when transparent = false (default: pure black).
color = "#000000"
# Wallpaper opacity (0.0 to 1.0).
opacity = 1.0

[wallpaper]
# Optional path to a wallpaper image rendered via the Kitty graphics protocol.
# Supports PNG, JPEG, WebP, etc. Example: path = "~/Pictures/wallpaper.png"
# path = ""
mode = "cover" # "cover", "contain", "stretch", "center", "tile"
# opacity = 0.35

[theme]
foreground = "#E6EDF3"
line_number = "#5C6773"
active_line_number = "#C9D1D9"
selection_bg = "#264F78"
current_line_bg = "#161B22"
status_fg = "#C9D1D9"
status_bg = "#11151C"
accent = "#58A6FF"
border = "#30363D"
"##;
        fs::write(path, default_toml)
    }

    pub fn effective_wallpaper_opacity(&self) -> f32 {
        self.wallpaper
            .opacity
            .unwrap_or(self.background.opacity)
            .clamp(0.0, 1.0)
    }

    pub fn expanded_wallpaper_path(&self) -> Option<PathBuf> {
        let raw = self.wallpaper.path.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        if let Some(rest) = raw.strip_prefix("~/") {
            Some(
                dirs::home_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join(rest),
            )
        } else {
            Some(PathBuf::from(raw))
        }
    }

    /// True if we should avoid painting opaque cell backgrounds (either user enabled
    /// `background.transparent` or a wallpaper is active via Kitty graphics layer).
    pub fn uses_transparent_cells(&self, has_wallpaper: bool) -> bool {
        self.background.transparent || has_wallpaper
    }

    pub fn bg_rgb(&self) -> [u8; 3] {
        parse_hex_rgb(&self.background.color).unwrap_or([0, 0, 0])
    }
}

pub fn parse_hex_color(hex: &str) -> Option<Color> {
    let [r, g, b] = parse_hex_rgb(hex)?;
    Some(Color::Rgb(r, g, b))
}

pub fn parse_hex_rgb(hex: &str) -> Option<[u8; 3]> {
    let s = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some([r, g, b])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_colors() {
        assert_eq!(parse_hex_rgb("#000000"), Some([0, 0, 0]));
        assert_eq!(parse_hex_rgb("#58A6FF"), Some([0x58, 0xA6, 0xFF]));
        assert_eq!(parse_hex_color("invalid"), None);
    }

    #[test]
    fn default_config_uses_pure_black() {
        let cfg = Config::default();
        assert!(!cfg.background.transparent);
        assert_eq!(cfg.bg_rgb(), [0, 0, 0]);
        assert_eq!(cfg.wallpaper.mode, WallpaperMode::Cover);
    }
}
