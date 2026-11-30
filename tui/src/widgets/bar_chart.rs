use blit::{Paint, PhysicalRect, Size, Ui, Widget, state};

use crate::{
    Context,
    cell::{Cell, CellStyle},
    color::Color,
    text::{FrameText, HorizontalAlign, TextOptions, TextRun, TextSource},
};

blit::builder! {
    #[derive(Clone, Copy, Debug)]
    pub struct BarChart<I> {
        new(bars: I),
        #[into]
        maximum: Option<u64> = None,
        bar_width: usize = 3,
        gap: usize = 1,
        color: Color = Color::Reset,
        label_color: Color = Color::Reset,
        #[into]
        background: Option<Color> = None,
    }
}

#[derive(Clone, Copy)]
struct FrameBar {
    value: u64,
    label: TextRun,
}

impl<'a, C, I, L> Widget<C, state::Insert> for BarChart<I>
where
    C: Context + Paint<FrameText>,
    I: IntoIterator<Item = (L, u64)>,
    I::IntoIter: ExactSizeIterator,
    L: Into<TextSource<'a>>,
{
    type Response = ();

    fn build(self, mut ui: Ui<'_, C, state::Insert>) {
        let bars = self.bars.into_iter();
        let len = bars.len();
        let width = len.saturating_mul(self.bar_width + self.gap).saturating_sub(self.gap) as i32;
        let scratch = ui.scratch();
        let context = ui.context_mut().as_mut();
        let mut stored = context.store.as_mut().slice::<FrameBar>(len);
        let mut max_value = 0u64;
        for (label, value) in bars {
            let label = match label.into() {
                TextSource::Borrowed(text) => context.renderer.text_run(text),
                TextSource::Formatted(arguments) => {
                    let text = scratch.fmt(arguments);
                    context.renderer.text_run(&text)
                }
            };
            max_value = max_value.max(value);
            stored.push(FrameBar { value, label });
        }
        let bars = stored.finish();
        let maximum = self.maximum.unwrap_or(max_value).max(1);
        let bar_width = self.bar_width;
        let gap = self.gap;
        let color = self.color;
        let label_color = self.label_color;
        let background = self.background;
        ui.measure(move |_, constraints| constraints.constrain(Size::new(width, 5)));
        ui.paint(move |cx, area| {
            const LEVELS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
            let (width, rows) = {
                let context = cx.context_mut().as_mut();
                let bars = context.store.view(bars);
                let mut cells = context.renderer.cells(area);
                let width = cells.columns();
                let rows = cells.rows();
                if let Some(background) = background {
                    cells.clear(Cell::new(' ').style(CellStyle::new().background(background)));
                }
                if rows == 0 || bar_width == 0 {
                    return;
                }
                let chart_rows = rows.saturating_sub(1);
                let bar_style = if let Some(background) = background {
                    CellStyle::new().foreground(color).background(background)
                } else {
                    CellStyle::new().foreground(color)
                };
                for (index, bar) in bars.iter().enumerate() {
                    let start = index * (bar_width + gap);
                    if start >= width {
                        break;
                    }
                    let mut eighths = ((bar.value as u128 * chart_rows as u128 * 8) / maximum as u128) as usize;
                    for y in (0..chart_rows).rev() {
                        if eighths == 0 {
                            break;
                        }
                        let level = eighths.min(8);
                        for x in start..(start + bar_width).min(width) {
                            cells.set_cell(x, y, Cell::new(LEVELS[level]).style(bar_style));
                        }
                        eighths = eighths.saturating_sub(8);
                    }
                }
                (width, rows)
            };
            for index in 0..len {
                let start = index * (bar_width + gap);
                if start >= width {
                    break;
                }
                let label = cx.context_mut().as_mut().store.view(bars)[index].label;
                let text = FrameText::new(label).color(label_color).options(
                    TextOptions::new()
                        .max_lines(1)
                        .horizontal_align(HorizontalAlign::Center),
                );
                let label_area = PhysicalRect::new(
                    area.x + start as i32,
                    area.y + (rows - 1) as i32,
                    bar_width.min(width - start) as i32,
                    1,
                );
                cx.context_mut().paint(label_area, &text);
            }
        });
    }
}
