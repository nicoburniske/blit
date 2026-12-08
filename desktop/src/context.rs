use std::sync::Arc;

use blit::{LogicalRect, Paint};
use blit_gui::text::TextSystem;
use blit_profile::FrameProfiler;
use winit::window::Window;

use crate::{GraphicsBackend, clipboard::Clipboard};

pub struct DesktopContext<G> {
    pub profiler: FrameProfiler,
    pub graphics: G,
    pub window: Arc<Window>,
    /// set by the window close request or by the app to exit after the frame
    /// clear inside [`Application::build`](crate::Application::build) to cancel closing
    pub quit: bool,
    pub(crate) clipboard: Option<Clipboard>,
    pub(crate) paste_requested: bool,
    pub(crate) pending_paste: Option<String>,
}

impl<G: GraphicsBackend> DesktopContext<G> {
    pub fn new(window: Arc<Window>, graphics: G) -> Self {
        let clipboard = Clipboard::new(window.clone());
        Self {
            profiler: FrameProfiler::default(),
            graphics,
            window,
            quit: false,
            clipboard,
            paste_requested: false,
            pending_paste: None,
        }
    }
}

impl<G: GraphicsBackend> blit::Context for DesktopContext<G> {
    type Scalar = f32;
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
