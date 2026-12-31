use std::sync::Arc;

use blit::LogicalRect;
use blit_gui::{Paint, text::TextSystem};
use blit_profile::FrameProfiler;
use winit::window::Window;

use crate::clipboard::Clipboard;

pub struct Platform<G> {
    pub graphics: G,
    pub profiler: FrameProfiler,
    pub window: Arc<Window>,
    /// set by the window close request or by the app to exit after the frame
    /// clear inside [`Application::build`](crate::Application::build) to cancel closing
    pub quit: bool,
    clipboard: Clipboard,
}

impl<G> Platform<G> {
    pub fn new(window: Arc<Window>, graphics: G) -> Self {
        let clipboard = Clipboard::new(&window);
        Self {
            profiler: FrameProfiler::default(),
            graphics,
            window,
            quit: false,
            clipboard,
        }
    }

    pub fn copy(&mut self, text: &str) {
        self.clipboard.copy(text);
    }

    pub fn paste(&self) -> Option<String> {
        self.clipboard.load()
    }
}

impl<G> blit::Context for Platform<G> {
    type Scalar = f32;
    type Platform = Self;

    fn platform(&self) -> &Self {
        self
    }

    fn platform_mut(&mut self) -> &mut Self {
        self
    }
}

impl<G: blit::HasFrameStore> blit::HasFrameStore for Platform<G> {
    fn store(&self) -> &blit::FrameStore {
        self.graphics.store()
    }

    fn store_mut(&mut self) -> blit::FrameStoreMut<'_> {
        self.graphics.store_mut()
    }
}

impl<G: Paint<T>, T> Paint<T> for Platform<G> {
    fn paint(&mut self, bounds: LogicalRect, command: &T) {
        self.graphics.paint(bounds, command);
    }
}

impl<G: blit_gui::HasText> blit_gui::HasText for Platform<G> {
    fn text(&mut self) -> &mut dyn TextSystem {
        self.graphics.text()
    }
}
