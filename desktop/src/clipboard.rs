use winit::window::Window;

#[cfg(target_os = "linux")]
pub struct Clipboard(Option<smithay_clipboard::Clipboard>);

#[cfg(target_os = "linux")]
impl Clipboard {
    pub fn new(window: &Window) -> Self {
        use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};

        let clipboard = window.display_handle().ok().and_then(|handle| match handle.as_raw() {
            // safety: winit's event loop owns the wayland display and outlives Runner
            RawDisplayHandle::Wayland(handle) => {
                Some(unsafe { smithay_clipboard::Clipboard::new(handle.display.as_ptr()) })
            }
            _ => None,
        });
        Self(clipboard)
    }

    pub fn copy(&mut self, text: &str) {
        if let Some(clipboard) = &self.0 {
            clipboard.store(text);
        }
    }

    pub fn paste(&self) -> Option<String> {
        self.0
            .as_ref()
            .and_then(|clipboard| clipboard.load().ok())
            .filter(|text| !text.is_empty())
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
