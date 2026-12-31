use blit::{Content, Ui};

use crate::{
    Platform,
    cell::{Cell, CellStyle},
    color::Color,
};

blit::builder! {
    /// fills the area with a solid background color
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Fill {
        new(color: Color),
    }
}

impl<C> Content<C> for Fill
where
    C: blit::Context<Scalar = i32, Platform = Platform>,
{
    fn insert(self, ui: &mut Ui<'_, C>) {
        ui.paint(move |cx, area| {
            cx.platform_mut()
                .renderer
                .cells(area)
                .clear(Cell::default().style(CellStyle::new().background(self.color)));
        });
    }
}
