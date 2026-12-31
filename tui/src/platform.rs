use blit::{FrameStore, FrameStoreMut, HasFrameStore};
use blit_profile::FrameProfiler;

use crate::{Renderer, RendererConfig};

/// rendering resources independent of terminal io and event loop ownership
pub struct Platform {
    pub profiler: FrameProfiler,
    pub renderer: Renderer,
    pub store: FrameStore,
    pub quit: bool,
    /// text queued to copy to the terminal clipboard after build
    pub copy: Option<String>,
}

impl Platform {
    pub fn new(renderer: Renderer) -> Self {
        Self {
            profiler: FrameProfiler::default(),
            renderer,
            store: FrameStore::default(),
            quit: false,
            copy: None,
        }
    }
}

impl Default for Platform {
    fn default() -> Self {
        Self::new(Renderer::new(RendererConfig::new()))
    }
}

impl blit::Context for Platform {
    type Scalar = i32;
    type Platform = Self;

    fn platform(&self) -> &Self {
        self
    }

    fn platform_mut(&mut self) -> &mut Self {
        self
    }
}

impl HasFrameStore for Platform {
    fn store(&self) -> &FrameStore {
        &self.store
    }

    fn store_mut(&mut self) -> FrameStoreMut<'_> {
        self.store.as_mut()
    }
}
