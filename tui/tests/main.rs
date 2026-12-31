use blit::{Size, Tree};
use blit_tui::{Platform, Renderer, RendererConfig};

mod block;
mod layout;
mod text_input;

fn setup(columns: u16, rows: u16) -> (Platform, Tree<Platform>) {
    let platform = Platform::new(Renderer::new(RendererConfig::new().columns(columns).rows(rows)));
    let tree = Tree::new(Size::new(i32::from(columns), i32::from(rows)));
    (platform, tree)
}
