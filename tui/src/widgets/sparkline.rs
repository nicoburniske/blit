use blit::{Size, Ui, Widget, state};

use crate::{
    TuiContext,
    cell::{Cell, CellStyle},
    color::Color,
};

blit::builder! {
    #[derive(Clone, Copy, Debug)]
    pub struct Sparkline<'a> {
        new(data: &'a [u64]),
        #[into]
        maximum: Option<u64> = None,
        color: Color = Color::Reset,
        #[into]
        background: Option<Color> = None,
    }
}

impl<C> Widget<C, state::Insert> for Sparkline<'_>
where
    C: blit::Context<Scalar = i32> + AsMut<TuiContext>,
{
    type Response = ();

    fn build(self, mut ui: Ui<'_, C, state::Insert>) {
        let len = self.data.len() as i32;
        let data = ui.context_mut().as_mut().store.as_mut().slice_from(self.data);
        let maximum = self.maximum;
        let color = self.color;
        let background = self.background;
        ui.measure(move |_, constraints| constraints.constrain(Size::new(len, 1)));
        ui.paint(move |cx, area| {
            const LEVELS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
            let context = cx.context_mut().as_mut();
            let data = context.store.view(data);
            let mut cells = context.renderer.cells(area);
            let width = cells.columns();
            let rows = cells.rows();
            let style = if let Some(background) = background {
                CellStyle::new().foreground(color).background(background)
            } else {
                CellStyle::new().foreground(color)
            };
            if let Some(background) = background {
                cells.clear(Cell::new(' ').style(CellStyle::new().background(background)));
            }
            let maximum = maximum
                .unwrap_or_else(|| data.iter().copied().max().unwrap_or(0))
                .max(1);
            for (x, value) in data.iter().copied().take(width).enumerate() {
                let mut eighths = ((value as u128 * rows as u128 * 8) / maximum as u128) as usize;
                for y in (0..rows).rev() {
                    if eighths == 0 {
                        break;
                    }
                    let level = eighths.min(8);
                    cells.set_cell(x, y, Cell::new(LEVELS[level]).style(style));
                    eighths = eighths.saturating_sub(8);
                }
            }
        });
    }
}
