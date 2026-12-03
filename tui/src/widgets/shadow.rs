use blit::{PhysicalPoint, PhysicalRect, Ui, Widget, state};

use crate::{
    TuiContext,
    cell::{Cell, CellStyle},
    color::Color,
};

blit::builder! {
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Shadow {
        new(color: Color),
        offset: PhysicalPoint = PhysicalPoint::new(1, 1),
    }
}

impl<C> Widget<C, state::Insert> for Shadow
where
    C: blit::Context<Scalar = i32> + AsMut<TuiContext>,
{
    type Response = ();

    fn build(self, mut ui: Ui<'_, C, state::Insert>) {
        ui.paint(move |cx, area| {
            let shifted = PhysicalRect {
                x: area.x + self.offset.x,
                y: area.y + self.offset.y,
                ..area
            };
            let left = area.x as isize;
            let top = area.y as isize;
            let right = (area.x + area.width) as isize;
            let bottom = (area.y + area.height) as isize;
            let origin_x = shifted.x as isize;
            let origin_y = shifted.y as isize;
            let mut cells = cx.context_mut().as_mut().renderer.cells(shifted);
            let style = CellStyle::new().background(self.color);
            for y in 0..cells.rows() {
                for x in 0..cells.columns() {
                    let screen_x = origin_x + x as isize;
                    let screen_y = origin_y + y as isize;
                    if (left..right).contains(&screen_x) && (top..bottom).contains(&screen_y) {
                        continue;
                    }
                    cells.set_cell(x, y, Cell::default().style(style));
                }
            }
        });
    }
}
