use arboard::{Clipboard, GetExtLinux, LinuxClipboardKind, SetExtLinux};

/// Manages Linux CLIPBOARD and PRIMARY selections via `arboard`,
/// degrading gracefully if no clipboard daemon/display server is available.
pub struct ClipboardManager {
    inner: Option<Clipboard>,
}

impl ClipboardManager {
    pub fn new() -> Self {
        let inner = match Clipboard::new() {
            Ok(cb) => Some(cb),
            Err(err) => {
                eprintln!("Warning: clipboard unavailable: {err}");
                None
            }
        };
        Self { inner }
    }

    pub fn set_clipboard(&mut self, text: &str) {
        if let Some(ref mut cb) = self.inner {
            let _ = cb.set_text(text.to_owned());
        }
    }

    pub fn get_clipboard(&mut self) -> Option<String> {
        let cb = self.inner.as_mut()?;
        cb.get_text().ok()
    }

    pub fn set_primary(&mut self, text: &str) {
        if let Some(ref mut cb) = self.inner {
            let _ = cb
                .set()
                .clipboard(LinuxClipboardKind::Primary)
                .text(text.to_owned());
        }
    }

    pub fn get_primary(&mut self) -> Option<String> {
        let cb = self.inner.as_mut()?;
        cb.get()
            .clipboard(LinuxClipboardKind::Primary)
            .text()
            .ok()
    }
}

/// Encodes pasted text for transmission to the PTY, applying bracketed paste framing
/// when enabled and sanitizing embedded end-bracket escape sequences.
pub fn encode_paste(text: &str, bracketed_paste: bool) -> Vec<u8> {
    if bracketed_paste {
        // Prevent pasted text from escaping bracketed paste mode prematurely
        let safe = text.replace("\x1b[201~", "");
        let mut out = Vec::with_capacity(safe.len() + 12);
        out.extend_from_slice(b"\x1b[200~");
        out.extend_from_slice(safe.as_bytes());
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        // Standard shells expect CR (\r) for newlines when not in bracketed paste mode
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}
