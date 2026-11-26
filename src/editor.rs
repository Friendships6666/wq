use crate::buffer::TextBuffer;
use crate::clipboard::Clipboard;
use crate::config::Config;
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthChar;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptMode {
    None,
    Find { query: String },
    SaveAs { input: String },
    GoToLine { input: String },
    ConfirmClose,
}

#[derive(Debug, Clone)]
pub struct StatusMessage {
    pub text: String,
    pub is_error: bool,
    pub expires_at: Instant,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ViewportLayout {
    pub text_x: u16,
    pub text_y: u16,
    pub text_width: u16,
    pub text_height: u16,
}

pub struct Editor {
    pub config: Config,
    pub buffer: TextBuffer,
    pub file_path: Option<PathBuf>,
    pub scroll_row: usize,
    pub scroll_col: usize,
    pub clipboard: Clipboard,
    pub prompt: PromptMode,
    pub status: Option<StatusMessage>,
    pub should_quit: bool,
    pub has_wallpaper: bool,
    pub layout: ViewportLayout,
    last_click: Option<(Instant, u16, u16, u8)>,
}

impl Editor {
    pub fn new(config: Config, file_path: Option<PathBuf>, has_wallpaper: bool) -> Self {
        let (buffer, status) = match &file_path {
            Some(path) if path.exists() => match TextBuffer::from_file(path) {
                Ok(buf) => (buf, None),
                Err(err) => (
                    TextBuffer::new(),
                    Some(StatusMessage {
                        text: format!("Failed to open {}: {}", path.display(), err),
                        is_error: true,
                        expires_at: Instant::now() + Duration::from_secs(5),
                    }),
                ),
            },
            _ => (TextBuffer::new(), None),
        };

        Self {
            config,
            buffer,
            file_path,
            scroll_row: 0,
            scroll_col: 0,
            clipboard: Clipboard::new(),
            prompt: PromptMode::None,
            status,
            should_quit: false,
            has_wallpaper,
            layout: ViewportLayout::default(),
            last_click: None,
        }
    }

    pub fn set_status(&mut self, text: impl Into<String>, is_error: bool) {
        self.status = Some(StatusMessage {
            text: text.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_secs(3),
        });
    }

    pub fn active_status(&self) -> Option<&StatusMessage> {
        self.status
            .as_ref()
            .filter(|s| Instant::now() < s.expires_at)
    }

    pub fn handle_event(&mut self, event: Event) {
        match event {
            Event::Key(key) => self.handle_key(key),
            Event::Mouse(mouse) => self.handle_mouse(mouse),
            Event::Paste(text) => self.handle_paste(&text),
            Event::Resize(_, _) => {
                self.ensure_cursor_visible();
            }
            _ => {}
        }
    }

    fn handle_paste(&mut self, text: &str) {
        match &mut self.prompt {
            PromptMode::Find { query } => {
                query.push_str(text);
            }
            PromptMode::SaveAs { input } | PromptMode::GoToLine { input } => {
                input.push_str(text.trim_matches(['\r', '\n']));
            }
            PromptMode::ConfirmClose => {}
            PromptMode::None => {
                self.buffer.insert_text(text);
                self.ensure_cursor_visible();
            }
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }

        if self.prompt != PromptMode::None {
            self.handle_prompt_key(key);
            return;
        }

        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let mut shift = key.modifiers.contains(KeyModifiers::SHIFT);

        if let KeyCode::Char(ch) = key.code {
            if ch.is_ascii_uppercase() {
                shift = true;
            }
            let lower = ch.to_ascii_lowercase();

            if ctrl && !alt {
                match lower {
                    // Close: Ctrl+D (and Ctrl+Shift+D)
                    'd' => {
                        self.request_close();
                        return;
                    }
                    // Copy: Ctrl+C / Ctrl+Shift+C
                    'c' => {
                        self.copy_selection();
                        return;
                    }
                    // Paste: Ctrl+V / Ctrl+Shift+V
                    'v' => {
                        self.paste_clipboard();
                        return;
                    }
                    // Cut: Ctrl+X / Ctrl+Shift+X
                    'x' => {
                        self.cut_selection();
                        return;
                    }
                    // Save / Save As: Ctrl+S / Ctrl+Shift+S
                    's' => {
                        if shift {
                            self.open_save_as();
                        } else {
                            self.save();
                        }
                        return;
                    }
                    // Undo / Redo: Ctrl+Z / Ctrl+Shift+Z
                    'z' => {
                        if shift {
                            if self.buffer.redo() {
                                self.ensure_cursor_visible();
                            }
                        } else if self.buffer.undo() {
                            self.ensure_cursor_visible();
                        }
                        return;
                    }
                    // Redo: Ctrl+Y
                    'y' => {
                        if self.buffer.redo() {
                            self.ensure_cursor_visible();
                        }
                        return;
                    }
                    // Select All: Ctrl+A
                    'a' => {
                        self.buffer.select_all();
                        return;
                    }
                    // Find: Ctrl+F
                    'f' => {
                        let prefill = self
                            .buffer
                            .selected_text()
                            .filter(|s| !s.contains('\n') && s.len() <= 64)
                            .unwrap_or_default();
                        self.prompt = PromptMode::Find { query: prefill };
                        return;
                    }
                    // Go to Line: Ctrl+G
                    'g' => {
                        self.prompt = PromptMode::GoToLine {
                            input: String::new(),
                        };
                        return;
                    }
                    _ => {}
                }
            }

            if !ctrl && !alt {
                let mut buf = [0u8; 4];
                let s = ch.encode_utf8(&mut buf);
                self.buffer.insert_text(s);
                self.ensure_cursor_visible();
                return;
            }
        }

        match key.code {
            KeyCode::Enter => {
                self.buffer.insert_newline(self.config.editor.auto_indent);
                self.ensure_cursor_visible();
            }
            KeyCode::Tab => {
                if shift {
                    self.buffer.unindent(self.config.editor.tab_size);
                } else {
                    self.buffer
                        .indent(self.config.editor.tab_size, self.config.editor.insert_spaces);
                }
                self.ensure_cursor_visible();
            }
            KeyCode::BackTab => {
                self.buffer.unindent(self.config.editor.tab_size);
                self.ensure_cursor_visible();
            }
            KeyCode::Backspace => {
                if ctrl {
                    self.buffer.backspace_word();
                } else {
                    self.buffer.backspace();
                }
                self.ensure_cursor_visible();
            }
            KeyCode::Delete => {
                if ctrl {
                    self.buffer.delete_word();
                } else {
                    self.buffer.delete_forward();
                }
                self.ensure_cursor_visible();
            }
            KeyCode::Left => {
                if ctrl {
                    self.buffer.move_word_left(shift);
                } else {
                    self.buffer.move_left(shift);
                }
                self.ensure_cursor_visible();
            }
            KeyCode::Right => {
                if ctrl {
                    self.buffer.move_word_right(shift);
                } else {
                    self.buffer.move_right(shift);
                }
                self.ensure_cursor_visible();
            }
            KeyCode::Up => {
                self.buffer.move_up(shift, 1);
                self.ensure_cursor_visible();
            }
            KeyCode::Down => {
                self.buffer.move_down(shift, 1);
                self.ensure_cursor_visible();
            }
            KeyCode::Home => {
                if ctrl {
                    self.buffer.move_to(0, shift);
                } else {
                    self.buffer.move_home(shift);
                }
                self.ensure_cursor_visible();
            }
            KeyCode::End => {
                if ctrl {
                    let len = self.buffer.len_chars();
                    self.buffer.move_to(len, shift);
                } else {
                    self.buffer.move_end(shift);
                }
                self.ensure_cursor_visible();
            }
            KeyCode::PageUp => {
                let step = (self.layout.text_height as usize).saturating_sub(2).max(1);
                self.buffer.move_up(shift, step);
                self.ensure_cursor_visible();
            }
            KeyCode::PageDown => {
                let step = (self.layout.text_height as usize).saturating_sub(2).max(1);
                self.buffer.move_down(shift, step);
                self.ensure_cursor_visible();
            }
            KeyCode::Esc => {
                self.buffer.clear_selection();
            }
            _ => {}
        }
    }

    fn handle_prompt_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);

        // Allow Ctrl+D inside ConfirmClose to immediately discard & quit
        if ctrl
            && let KeyCode::Char(c) = key.code
            && c.eq_ignore_ascii_case(&'d')
        {
            if matches!(self.prompt, PromptMode::ConfirmClose) {
                self.should_quit = true;
            } else {
                self.prompt = PromptMode::None;
                self.request_close();
            }
            return;
        }

        match &mut self.prompt {
            PromptMode::ConfirmClose => match key.code {
                KeyCode::Esc => {
                    self.prompt = PromptMode::None;
                }
                KeyCode::Char(c) if c.eq_ignore_ascii_case(&'s') => {
                    self.prompt = PromptMode::None;
                    if self.save() {
                        self.should_quit = true;
                    }
                }
                KeyCode::Char(c) if c.eq_ignore_ascii_case(&'d') || c.eq_ignore_ascii_case(&'n') => {
                    self.should_quit = true;
                }
                _ => {}
            },
            PromptMode::Find { query } => match key.code {
                KeyCode::Esc => {
                    self.prompt = PromptMode::None;
                }
                KeyCode::Enter => {
                    let q = query.clone();
                    if !self.buffer.find_next(&q, !shift) {
                        self.set_status(format!("Not found: {}", q), false);
                    } else {
                        self.ensure_cursor_visible();
                    }
                }
                KeyCode::Backspace => {
                    query.pop();
                }
                KeyCode::Char(c) if !ctrl => {
                    query.push(c);
                }
                _ => {}
            },
            PromptMode::SaveAs { input } => match key.code {
                KeyCode::Esc => {
                    self.prompt = PromptMode::None;
                }
                KeyCode::Enter => {
                    let path_str = input.trim().to_string();
                    self.prompt = PromptMode::None;
                    if !path_str.is_empty() {
                        self.file_path = Some(PathBuf::from(path_str));
                        self.save();
                    }
                }
                KeyCode::Backspace => {
                    input.pop();
                }
                KeyCode::Char(c) if !ctrl => {
                    input.push(c);
                }
                _ => {}
            },
            PromptMode::GoToLine { input } => match key.code {
                KeyCode::Esc => {
                    self.prompt = PromptMode::None;
                }
                KeyCode::Enter => {
                    let target = input.trim().parse::<usize>().ok();
                    self.prompt = PromptMode::None;
                    if let Some(line_1based) = target {
                        let line_idx = line_1based.saturating_sub(1);
                        let pos = self.buffer.line_col_to_char(line_idx, 0);
                        self.buffer.move_to(pos, false);
                        self.ensure_cursor_visible();
                    }
                }
                KeyCode::Backspace => {
                    input.pop();
                }
                KeyCode::Char(c) if c.is_ascii_digit() && !ctrl => {
                    input.push(c);
                }
                _ => {}
            },
            PromptMode::None => {}
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) {
        if self.prompt != PromptMode::None {
            return;
        }
        let shift = mouse.modifiers.contains(KeyModifiers::SHIFT);

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let now = Instant::now();
                let clicks = match self.last_click {
                    Some((t, col, row, count))
                        if now.duration_since(t) < Duration::from_millis(400)
                            && col == mouse.column
                            && row == mouse.row =>
                    {
                        (count % 3) + 1
                    }
                    _ => 1,
                };
                self.last_click = Some((now, mouse.column, mouse.row, clicks));

                if let Some(pos) = self.screen_to_char_pos(mouse.column, mouse.row) {
                    match clicks {
                        2 => self.buffer.select_word_at(pos),
                        3 => {
                            let line = self.buffer.rope.char_to_line(pos);
                            self.buffer.select_line_at(line);
                        }
                        _ => self.buffer.move_to(pos, shift),
                    }
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if mouse.row < self.layout.text_y && self.scroll_row > 0 {
                    self.scroll_row -= 1;
                } else if mouse.row >= self.layout.text_y + self.layout.text_height {
                    let max_scroll = self.buffer.len_lines().saturating_sub(1);
                    if self.scroll_row < max_scroll {
                        self.scroll_row += 1;
                    }
                }
                if let Some(pos) = self.screen_to_char_pos(mouse.column, mouse.row) {
                    self.buffer.move_to(pos, true);
                }
            }
            MouseEventKind::ScrollUp => {
                if shift {
                    self.scroll_col = self.scroll_col.saturating_sub(4);
                } else {
                    self.scroll_row = self.scroll_row.saturating_sub(3);
                }
            }
            MouseEventKind::ScrollDown => {
                if shift {
                    self.scroll_col = self.scroll_col.saturating_add(4);
                } else {
                    let max_scroll = self.buffer.len_lines().saturating_sub(1);
                    self.scroll_row = (self.scroll_row + 3).min(max_scroll);
                }
            }
            MouseEventKind::ScrollLeft => {
                self.scroll_col = self.scroll_col.saturating_sub(4);
            }
            MouseEventKind::ScrollRight => {
                self.scroll_col = self.scroll_col.saturating_add(4);
            }
            _ => {}
        }
    }

    fn screen_to_char_pos(&self, col: u16, row: u16) -> Option<usize> {
        if self.layout.text_height == 0 || self.layout.text_width == 0 {
            return None;
        }
        let rel_row = row.saturating_sub(self.layout.text_y) as usize;
        let line_idx = (self.scroll_row + rel_row).min(self.buffer.len_lines().saturating_sub(1));

        let rel_col = col.saturating_sub(self.layout.text_x) as usize;
        let target_visual_col = self.scroll_col + rel_col;

        let line_text = self.buffer.line_text(line_idx);
        let tab_size = self.config.editor.tab_size.max(1);
        let mut visual_x = 0usize;
        let mut char_col = 0usize;

        for ch in line_text.chars() {
            let w = char_display_width(ch, visual_x, tab_size);
            if visual_x + w / 2 >= target_visual_col && target_visual_col <= visual_x + w {
                break;
            }
            if visual_x >= target_visual_col {
                break;
            }
            visual_x += w;
            char_col += 1;
        }

        Some(self.buffer.line_col_to_char(line_idx, char_col))
    }

    fn copy_selection(&mut self) {
        if let Some(text) = self.buffer.selected_text() {
            let chars = text.chars().count();
            self.clipboard.set_text(&text);
            self.set_status(format!("Copied {} chars", chars), false);
        }
    }

    fn cut_selection(&mut self) {
        if let Some(text) = self.buffer.delete_selection() {
            let chars = text.chars().count();
            self.clipboard.set_text(&text);
            self.ensure_cursor_visible();
            self.set_status(format!("Cut {} chars", chars), false);
        }
    }

    fn paste_clipboard(&mut self) {
        let text = self.clipboard.get_text();
        if !text.is_empty() {
            self.buffer.insert_text(&text);
            self.ensure_cursor_visible();
        }
    }

    fn request_close(&mut self) {
        if self.buffer.dirty {
            self.prompt = PromptMode::ConfirmClose;
        } else {
            self.should_quit = true;
        }
    }

    fn open_save_as(&mut self) {
        let prefill = self
            .file_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        self.prompt = PromptMode::SaveAs { input: prefill };
    }

    fn save(&mut self) -> bool {
        let Some(path) = self.file_path.clone() else {
            self.open_save_as();
            return false;
        };
        match self.buffer.save_to_file(&path) {
            Ok(()) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                self.set_status(format!("Saved {}", name), false);
                true
            }
            Err(err) => {
                self.set_status(format!("Save failed: {}", err), true);
                false
            }
        }
    }

    pub fn cursor_visual_col(&self) -> usize {
        let line_idx = self.buffer.cursor_line();
        let col_chars = self.buffer.cursor_col();
        let line_text = self.buffer.line_text(line_idx);
        let tab_size = self.config.editor.tab_size.max(1);
        let mut visual_x = 0usize;
        for ch in line_text.chars().take(col_chars) {
            visual_x += char_display_width(ch, visual_x, tab_size);
        }
        visual_x
    }

    pub fn ensure_cursor_visible(&mut self) {
        let h = self.layout.text_height as usize;
        let w = self.layout.text_width as usize;
        if h == 0 || w == 0 {
            return;
        }

        let cur_line = self.buffer.cursor_line();
        let margin = self.config.editor.scroll_margin.min(h / 2);

        if cur_line < self.scroll_row + margin {
            self.scroll_row = cur_line.saturating_sub(margin);
        } else if cur_line >= self.scroll_row + h.saturating_sub(margin) {
            self.scroll_row = cur_line + margin + 1 - h;
        }

        let cur_x = self.cursor_visual_col();
        let h_margin = 4.min(w / 2);
        if cur_x < self.scroll_col + h_margin {
            self.scroll_col = cur_x.saturating_sub(h_margin);
        } else if cur_x >= self.scroll_col + w.saturating_sub(h_margin) {
            self.scroll_col = cur_x + h_margin + 1 - w;
        }
    }
}

pub fn char_display_width(ch: char, current_col: usize, tab_size: usize) -> usize {
    if ch == '\t' {
        tab_size - (current_col % tab_size)
    } else {
        ch.width().unwrap_or(0).max(if ch.is_control() { 0 } else { 1 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyEventState, KeyModifiers};

    fn key(code: KeyCode, modifiers: KeyModifiers) -> Event {
        Event::Key(KeyEvent {
            code,
            modifiers,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        })
    }

    #[test]
    fn modern_shortcuts_work_with_and_without_shift() {
        let mut ed = Editor::new(Config::default(), None, false);
        ed.handle_event(key(KeyCode::Char('h'), KeyModifiers::NONE));
        ed.handle_event(key(KeyCode::Char('i'), KeyModifiers::NONE));
        ed.handle_event(key(KeyCode::Char('a'), KeyModifiers::CONTROL));
        assert_eq!(ed.buffer.selected_text().as_deref(), Some("hi"));

        // Ctrl+Shift+C copies selection
        ed.handle_event(key(
            KeyCode::Char('C'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ));
        assert_eq!(ed.clipboard.get_text(), "hi");

        // Move to end and Ctrl+V pastes
        ed.handle_event(key(KeyCode::End, KeyModifiers::NONE));
        ed.handle_event(key(KeyCode::Char('v'), KeyModifiers::CONTROL));
        assert_eq!(ed.buffer.rope.to_string(), "hihi");
    }

    #[test]
    fn ctrl_d_closes_clean_or_prompts_when_dirty() {
        let mut clean_ed = Editor::new(Config::default(), None, false);
        clean_ed.handle_event(key(KeyCode::Char('d'), KeyModifiers::CONTROL));
        assert!(clean_ed.should_quit);

        let mut dirty_ed = Editor::new(Config::default(), None, false);
        dirty_ed.handle_event(key(KeyCode::Char('x'), KeyModifiers::NONE));
        dirty_ed.handle_event(key(KeyCode::Char('d'), KeyModifiers::CONTROL));
        assert!(!dirty_ed.should_quit);
        assert_eq!(dirty_ed.prompt, PromptMode::ConfirmClose);

        // Pressing 'd' in ConfirmClose discards and quits
        dirty_ed.handle_event(key(KeyCode::Char('d'), KeyModifiers::NONE));
        assert!(dirty_ed.should_quit);
    }
}
