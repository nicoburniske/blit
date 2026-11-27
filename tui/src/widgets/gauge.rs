use blit::{Paint, PhysicalRect, Size, Ui, Widget, state};

use crate::{
    Context,
    cell::{Cell, CellStyle},
    color::Color,
    text::{FrameText, HorizontalAlign, TextAttributes, TextLayoutRequest, TextOptions, TextWrap},
};

blit::builder! {
    #[derive(Clone, Copy, Debug)]
    pub struct Gauge<'a> {
        new(ratio: f64),
        #[into]
        label: Option<&'a str> = None,
        filled: Color = Color::GREEN,
        unfilled: Color = Color::Reset,
        label_color: Color = Color::Reset,
    }
}

impl<C> Widget<C, state::Insert> for Gauge<'_>
where
    C: Context + Paint<FrameText>,
{
    type Response = ();

    fn build(self, mut ui: Ui<'_, C, state::Insert>) {
        let ratio = self.ratio.clamp(0.0, 1.0);
        let label = self
            .label
            .map(|label| ui.context_mut().as_mut().renderer.text_run(label));
        let filled_color = self.filled;
        let unfilled_color = self.unfilled;
        let label_color = self.label_color;
        ui.measure(move |cx, constraints| {
            let width = label.map_or_else(
                || percentage_label(ratio).1 as i32,
                |label| {
                    cx.as_mut()
                        .renderer
                        .measure_text(&TextLayoutRequest {
                            text: label,
                            wrap: TextWrap::None,
                            max_width: None,
                            max_lines: Some(1),
                        })
                        .width
                },
            );
            constraints.constrain(Size::new(width.max(1), 1))
        });
        ui.paint(move |cx, area| {
            {
                let mut cells = cx.context_mut().as_mut().renderer.cells(area);
                let width = cells.columns();
                let rows = cells.rows();
                let filled = (width as f64 * ratio).round() as usize;
                for y in 0..rows {
                    for x in 0..width {
                        let background = if x < filled { filled_color } else { unfilled_color };
                        cells.set_cell(x, y, Cell::new(' ').style(CellStyle::new().background(background)));
                    }
                }
                if rows == 0 {
                    return;
                }
                let style = |x| {
                    CellStyle::new()
                        .foreground(label_color)
                        .background(if x < filled { filled_color } else { unfilled_color })
                        .attributes(TextAttributes::BOLD)
                };
                if label.is_none() {
                    let (label, label_width) = percentage_label(ratio);
                    let label_width = label_width.min(width);
                    let start = (width - label_width) / 2;
                    for (offset, character) in label.into_iter().take(label_width).enumerate() {
                        let x = start + offset;
                        cells.set_cell(x, rows / 2, Cell::new(character).style(style(x)));
                    }
                }
            }
            if let Some(label) = label {
                let text = FrameText::new(label)
                    .color(label_color)
                    .attributes(TextAttributes::BOLD)
                    .options(
                        TextOptions::new()
                            .max_lines(1)
                            .horizontal_align(HorizontalAlign::Center),
                    );
                let row = PhysicalRect::new(area.x, area.y + area.height / 2, area.width, 1);
                cx.context_mut().paint(row, &text);
            }
        });
    }
}

fn percentage_label(ratio: f64) -> ([char; 4], usize) {
    let percentage = (ratio.clamp(0.0, 1.0) * 100.0).round() as usize;
    if percentage == 100 {
        (['1', '0', '0', '%'], 4)
    } else if percentage >= 10 {
        (
            [
                char::from(b'0' + (percentage / 10) as u8),
                char::from(b'0' + (percentage % 10) as u8),
                '%',
                ' ',
            ],
            3,
        )
    } else {
        ([char::from(b'0' + percentage as u8), '%', ' ', ' '], 2)
    }
}
