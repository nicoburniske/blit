use blit::{Corners, FrameStore, FrameStoreMut, HasFrameStore, Paint, PhysicalRect};
use blit_profile::{FrameProfiler, StageId};

use crate::{RendererConfig, TuiRenderer, image::Image, text::FrameText};

/// rendering resources independent of terminal io and event loop ownership
pub struct TuiContext {
    pub profiler: FrameProfiler,
    pub renderer: TuiRenderer,
    pub store: FrameStore,
    pub should_quit: bool,
    pub(crate) stages: Stages,
    pub(crate) pending_copy: Option<String>,
    pub(crate) pending_paste: Option<String>,
}

#[derive(Clone, Copy)]
pub struct Stages {
    pub build: StageId,
    pub layout: StageId,
    pub paint: StageId,
    pub present: StageId,
}

impl Default for TuiContext {
    fn default() -> Self {
        Self::new(TuiRenderer::new(RendererConfig::new()))
    }
}

impl blit::Context for TuiContext {
    type Scalar = i32;

    // cells cannot show rounded corners
    fn push_clip(&mut self, area: PhysicalRect, _: Corners<i32>) {
        self.renderer.push_clip(area);
    }

    fn pop_clip(&mut self) {
        self.renderer.pop_clip();
    }
}

impl HasFrameStore for TuiContext {
    fn store(&self) -> &FrameStore {
        &self.store
    }

    fn store_mut(&mut self) -> FrameStoreMut<'_> {
        self.store.as_mut()
    }
}

impl blit_widget::Context for TuiContext {
    const SLOP: i32 = 1;
    const MOUSE_SLOP: i32 = 1;
}

impl blit_widget::Clipboard for TuiContext {
    fn copy(&mut self, text: &str) {
        self.pending_copy = Some(text.into());
    }

    fn request_paste(&mut self) {}

    fn paste(&self) -> Option<&str> {
        self.pending_paste.as_deref()
    }
}

impl AsMut<TuiContext> for TuiContext {
    fn as_mut(&mut self) -> &mut TuiContext {
        self
    }
}

impl TuiContext {
    pub fn new(renderer: TuiRenderer) -> Self {
        let mut profiler = FrameProfiler::default();
        let stages = Stages {
            build: profiler.register("build"),
            layout: profiler.register("layout"),
            paint: profiler.register("paint"),
            present: profiler.register("present"),
        };
        Self {
            profiler,
            renderer,
            store: FrameStore::default(),
            should_quit: false,
            stages,
            pending_copy: None,
            pending_paste: None,
        }
    }
}

impl Paint<Image> for TuiContext {
    fn paint(&mut self, area: PhysicalRect, image: &Image) {
        self.renderer.paint_image(area, image);
    }
}

impl Paint<FrameText> for TuiContext {
    fn paint(&mut self, area: PhysicalRect, text: &FrameText) {
        self.renderer.paint_text(area, text);
    }
}
