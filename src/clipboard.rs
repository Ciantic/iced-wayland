use crate::core::clipboard;

/// A Wayland clipboard.
pub struct Clipboard {
    clipboard_wayland: smithay_clipboard::Clipboard
}

impl Clipboard {
    /// Create a new Wayland clipboard.
    pub fn new(clipboard: smithay_clipboard::Clipboard) -> Self {
        Self {
            clipboard_wayland: clipboard
        }
    }
}

impl clipboard::Clipboard for Clipboard {
    fn read(&self, _kind: clipboard::Kind) -> Option<String> {
        match _kind {
            clipboard::Kind::Standard => {
                self.clipboard_wayland.load().ok()
            }
            clipboard::Kind::Primary => {
                self.clipboard_wayland.load().ok()
            }
        }
    }

    fn write(&mut self, _kind: clipboard::Kind, _contents: String) {
        match _kind {
            clipboard::Kind::Standard => {
                self.clipboard_wayland.store(_contents);
            }
            clipboard::Kind::Primary => {
                self.clipboard_wayland.store(_contents);
            }
        }
    }
}
