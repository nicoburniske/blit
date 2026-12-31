use winit::window::Window;

#[cfg(target_os = "linux")]
pub enum Clipboard {
    Wayland(smithay_clipboard::Clipboard),
    X11(Box<x11_clipboard::Clipboard>),
    None,
}

#[cfg(target_os = "linux")]
impl Clipboard {
    pub fn new(window: &Window) -> Self {
        use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};

        let Ok(handle) = window.display_handle() else {
            return Self::None;
        };
        match handle.as_raw() {
            // safety: winit's event loop owns the wayland display and outlives Runner
            RawDisplayHandle::Wayland(handle) => {
                Self::Wayland(unsafe { smithay_clipboard::Clipboard::new(handle.display.as_ptr()) })
            }
            RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_) => {
                x11_clipboard::Clipboard::new().map_or(Self::None, |clipboard| Self::X11(Box::new(clipboard)))
            }
            _ => Self::None,
        }
    }

    pub fn copy(&mut self, text: &str) {
        match self {
            Self::Wayland(clipboard) => clipboard.store(text),
            Self::X11(clipboard) => {
                let _ = clipboard.store(
                    clipboard.getter.atoms.clipboard,
                    clipboard.getter.atoms.utf8_string,
                    text,
                );
            }
            Self::None => {}
        }
    }

    pub fn paste(&self) -> Option<String> {
        let text = match self {
            Self::Wayland(clipboard) => clipboard.load().ok(),
            Self::X11(clipboard) => clipboard
                .load(
                    clipboard.getter.atoms.clipboard,
                    clipboard.getter.atoms.utf8_string,
                    clipboard.getter.atoms.property,
                    std::time::Duration::from_millis(500),
                )
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok()),
            Self::None => None,
        };
        text.filter(|text| !text.is_empty())
    }
}

#[cfg(target_os = "macos")]
pub struct Clipboard;

#[cfg(target_os = "macos")]
impl Clipboard {
    pub fn new(_: &Window) -> Self {
        Self
    }

    pub fn copy(&mut self, text: &str) {
        use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
        use objc2_foundation::NSString;

        unsafe {
            let pasteboard = NSPasteboard::generalPasteboard();
            pasteboard.clearContents();
            let text = NSString::from_str(text);
            pasteboard.setString_forType(&text, NSPasteboardTypeString);
        }
    }

    pub fn paste(&self) -> Option<String> {
        use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};

        let text = unsafe {
            let pasteboard = NSPasteboard::generalPasteboard();
            pasteboard.stringForType(NSPasteboardTypeString).map(|s| s.to_string())
        };
        text.filter(|text| !text.is_empty())
    }
}

#[cfg(target_os = "windows")]
pub struct Clipboard;

#[cfg(target_os = "windows")]
impl Clipboard {
    pub fn new(_: &Window) -> Self {
        Self
    }

    pub fn copy(&mut self, text: &str) {
        let _ = clipboard_win::set_clipboard_string(text);
    }

    pub fn paste(&self) -> Option<String> {
        clipboard_win::get_clipboard_string()
            .ok()
            .filter(|text| !text.is_empty())
    }
}
