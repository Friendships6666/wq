use arboard::Clipboard as SystemClipboard;
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use std::io::{self, Write};

/// Handles copy/paste using Linux system clipboard (Wayland/X11 via arboard),
/// an in-process fallback buffer, and OSC 52 terminal clipboard sync on copy.
pub struct Clipboard {
    system: Option<SystemClipboard>,
    internal: String,
}

impl Clipboard {
    pub fn new() -> Self {
        let system = SystemClipboard::new().ok();
        Self {
            system,
            internal: String::new(),
        }
    }

    pub fn set_text(&mut self, text: &str) {
        self.internal = text.to_string();
        if let Some(cb) = self.system.as_mut() {
            let _ = cb.set_text(text.to_string());
        }
        // Also emit OSC 52 so Ghostty/Kitty/SSH sessions stay synced.
        let encoded = BASE64.encode(text.as_bytes());
        let mut stdout = io::stdout();
        let _ = write!(stdout, "\x1b]52;c;{}\x07", encoded);
        let _ = stdout.flush();
    }

    pub fn get_text(&mut self) -> String {
        if let Some(cb) = self.system.as_mut()
            && let Ok(text) = cb.get_text()
            && !text.is_empty()
        {
            self.internal = text.clone();
            return text;
        }
        self.internal.clone()
    }
}
