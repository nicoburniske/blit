use std::sync::Arc;

use blit::{LogicalRect, Paint};
use blit_gui::{
    image::{ImageData, ImageHandle},
    style::BorderRadius,
    text::TextSystem,
};
use blit_profile::FrameProfiler;
use winit::window::Window;

use crate::{GraphicsBackend, GraphicsError, clipboard::Clipboard};

pub struct DesktopContext<G> {
    pub profiler: FrameProfiler,
    pub graphics: G,
    pub quit: bool,
    pub(crate) clipboard: Option<Clipboard>,
    pub(crate) paste_requested: bool,
    pub(crate) pending_paste: Option<String>,
    pub(crate) window: Option<Arc<Window>>,
}

impl<G: GraphicsBackend> DesktopContext<G> {
    pub fn new(graphics: G) -> Self {
        Self {
            profiler: FrameProfiler::default(),
            graphics,
            quit: false,
            clipboard: None,
            paste_requested: false,
            pending_paste: None,
            window: None,
        }
    }

    /// Sets the native window title and returns whether a window was available.
    pub fn set_title(&self, title: &str) -> bool {
        let Some(window) = &self.window else {
            return false;
        };
        window.set_title(title);
        true
    }

    pub fn create_image(&mut self, data: ImageData) -> Result<ImageHandle, GraphicsError> {
        self.graphics.create_image(data)
    }
}

impl<G: GraphicsBackend> blit::Context for DesktopContext<G> {
    type Scalar = f32;

    fn push_clip(&mut self, area: LogicalRect, radius: BorderRadius) {
        self.graphics.push_clip(area, radius);
    }

    fn pop_clip(&mut self) {
        self.graphics.pop_clip();
    }
}

impl<G: GraphicsBackend> blit::HasFrameStore for DesktopContext<G> {
    fn store(&self) -> &blit::FrameStore {
        self.graphics.store()
    }

    fn store_mut(&mut self) -> blit::FrameStoreMut<'_> {
        self.graphics.store_mut()
    }
}

impl<G: GraphicsBackend> blit_widget::Context for DesktopContext<G> {
    const SLOP: f32 = 6.0;
    const MOUSE_SLOP: f32 = 2.0;
}

impl<G: GraphicsBackend> blit_widget::Clipboard for DesktopContext<G> {
    fn copy(&mut self, text: &str) {
        if let Some(clipboard) = &mut self.clipboard {
            clipboard.copy(text);
        }
    }

    fn request_paste(&mut self) {
        self.paste_requested = true;
    }

    fn paste(&self) -> Option<&str> {
        self.pending_paste.as_deref()
    }
}

impl<G: GraphicsBackend + Paint<T>, T> Paint<T> for DesktopContext<G> {
    fn paint(&mut self, bounds: LogicalRect, command: &T) {
        self.graphics.paint(bounds, command);
    }
}

impl<G> AsMut<DesktopContext<G>> for DesktopContext<G> {
    fn as_mut(&mut self) -> &mut DesktopContext<G> {
        self
    }
}

impl<G: GraphicsBackend> blit_gui::Context for DesktopContext<G> {
    fn text(&mut self) -> &mut dyn TextSystem {
        self.graphics.text()
    }
}
