use std::sync::Arc;

use blit::{LogicalRect, Paint};
use blit_gui::text::TextSystem;
use blit_profile::FrameProfiler;
use winit::window::Window;

use crate::{GraphicsBackend, clipboard::Clipboard};

pub struct Platform<G> {
    pub profiler: FrameProfiler,
    pub graphics: G,
    pub window: Arc<Window>,
    /// set by the window close request or by the app to exit after the frame
    /// clear inside [`Application::build`](crate::Application::build) to cancel closing
    pub quit: bool,
    pub(crate) clipboard: Option<Clipboard>,
    pub(crate) paste_requested: bool,
}

impl<G: GraphicsBackend> Platform<G> {
    pub fn new(window: Arc<Window>, graphics: G) -> Self {
        let clipboard = Clipboard::new(window.clone());
        Self {
            profiler: FrameProfiler::default(),
            graphics,
            window,
            quit: false,
            clipboard,
            paste_requested: false,
        }
    }
}

impl<G: GraphicsBackend> blit::Context for Platform<G> {
    type Scalar = f32;
    type Platform = Self;

    fn platform(&self) -> &Self {
        self
    }

    fn platform_mut(&mut self) -> &mut Self {
        self
    }
}

impl<G: GraphicsBackend> blit::HasFrameStore for Platform<G> {
    fn store(&self) -> &blit::FrameStore {
        self.graphics.store()
    }

    fn store_mut(&mut self) -> blit::FrameStoreMut<'_> {
        self.graphics.store_mut()
    }
}

impl<G: GraphicsBackend> blit_widget::Clipboard for Platform<G> {
    fn copy(&mut self, text: &str) {
        if let Some(clipboard) = &mut self.clipboard {
            clipboard.copy(text);
        }
    }

    fn request_paste(&mut self) {
        self.paste_requested = true;
    }
}

impl<G: GraphicsBackend + blit::Context<Scalar = f32> + Paint<T>, T> Paint<T> for Platform<G> {
    fn paint(&mut self, bounds: LogicalRect, command: &T) {
        self.graphics.paint(bounds, command);
    }
}

impl<G: GraphicsBackend> blit_gui::HasText for Platform<G> {
    fn text(&mut self) -> &mut dyn TextSystem {
        self.graphics.text()
    }
}
