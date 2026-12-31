use blit::LogicalRect;
use blit_gui::{Paint, text::TextSystem};
use blit_profile::FrameProfiler;

pub struct Platform<G> {
    pub graphics: G,
    pub profiler: FrameProfiler,
    /// set by the window close request or by the app to exit after the frame
    /// clear inside [`Application::build`](crate::Application::build) to cancel closing
    pub quit: bool,
    /// text queued to copy to the system clipboard after build
    pub copy: Option<String>,
    /// set to read the system clipboard and deliver [`blit::input::Input::Paste`]
    pub paste: bool,
}

impl<G> Platform<G> {
    pub fn new(graphics: G) -> Self {
        Self {
            graphics,
            profiler: FrameProfiler::default(),
            quit: false,
            copy: None,
            paste: false,
        }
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
