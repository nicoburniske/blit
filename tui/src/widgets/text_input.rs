use blit::{KeyboardEvent, Paint, PhysicalRect, Sides, Ui, Widget};
pub use blit_widget::text_input::{Edit, Response as TextInputResponse, default_keymap, multiline_keymap};
pub type TextInputState = blit_widget::text_input::State<i32>;

use crate::{
    Context,
    cell::{Cell, CellStyle},
    color::Color,
    text::{FrameText, TextAttributes, TextLayoutRequest, TextOptions, TextRequest, TextWrap},
};

blit::builder! {
    /// single or multiline text editing with configurable keyboard bindings
    ///
    /// [`Self::keymap`] overrides [`default_keymap`] (or [`multiline_keymap`] when [`Self::multiline`] is set).
    /// return `None` to let an event bubble.
    pub struct TextInput<'a> {
        new(state: &'a mut TextInputState, value: &'a mut String),
        multiline: bool = false,
        #[into]
        keymap: Option<fn(KeyboardEvent<'_>) -> Option<Edit>> = None,
        #[into]
        background: Option<Color> = None,
        placeholder: &'a str = "",
        padding: Sides<i32> = Sides::all(0),
        color: Color = Color::Reset,
        placeholder_color: Color = Color::DARK_GRAY,
        selection_background: Color = Color::BLUE,
        cursor_background: Color = Color::DARK_GRAY,
        attributes: TextAttributes = TextAttributes::NONE,
    }
}

impl<C> Widget<C> for TextInput<'_>
where
    C: Context + Paint<FrameText>,
{
    type Response = TextInputResponse;

    fn build(self, mut ui: Ui<'_, C>) -> Self::Response {
        let Self {
            state,
            value,
            multiline,
            keymap,
            background,
            placeholder,
            padding,
            color,
            placeholder_color,
            selection_background,
            cursor_background,
            attributes,
        } = self;
        let options = if multiline {
            TextOptions::new().wrap(TextWrap::Word)
        } else {
            TextOptions::new().max_lines(1)
        };
        let (response, focused) = blit_widget::text_input::drive(
            &mut ui,
            state,
            value,
            multiline,
            keymap,
            padding,
            |cx, text, area, offset, position| {
                let run = cx.as_mut().renderer.text_run(text);
                let request = TextRequest {
                    text: run,
                    offset_x: offset.x,
                    offset_y: offset.y,
                    options,
                };
                cx.as_mut().renderer.text_offset_at_position(area, &request, position)
            },
            |cx, text, area, offset, cursor| {
                let run = cx.as_mut().renderer.text_run(text);
                let request = TextRequest {
                    text: run,
                    offset_x: offset.x,
                    offset_y: offset.y,
                    options,
                };
                let mut rect = [PhysicalRect::default()];
                (cx.as_mut()
                    .renderer
                    .text_range_rects(area, &request, cursor..cursor, &mut rect)
                    != 0)
                    .then_some(rect[0])
            },
        );
        let text = ui.context_mut().as_mut().renderer.text_run(value);
        let display = if value.is_empty() && !placeholder.is_empty() {
            ui.context_mut().as_mut().renderer.text_run(placeholder)
        } else {
            text
        };
        let (cursor, anchor, offset) = (state.cursor, state.anchor, state.offset);
        ui.measure(move |cx, constraints| {
            let max_width = (multiline && constraints.max.width != i32::MAX)
                .then_some((constraints.max.width - padding.size().width).max(0));
            let size = cx.as_mut().renderer.measure_text(&TextLayoutRequest {
                text: display,
                wrap: options.wrap,
                max_width,
                max_lines: options.max_lines,
            });
            constraints.constrain(size + padding.size())
        });
        ui.paint(move |cx, area| {
            let renderer = &mut cx.context_mut().as_mut().renderer;
            let area = area.inset(padding);
            if let Some(background) = background {
                renderer
                    .cells(area)
                    .clear(Cell::default().style(CellStyle::new().background(background)));
            }
            let request = TextRequest {
                text,
                offset_x: offset.x,
                offset_y: offset.y,
                options,
            };
            let (start, end) = (cursor.min(anchor), cursor.max(anchor));
            if start != end {
                let mut rects = [PhysicalRect::default(); 64];
                let count = renderer.text_range_rects(area, &request, start..end, &mut rects);
                for rect in &rects[..count] {
                    if let Some(selection) = rect.intersection(area) {
                        renderer
                            .cells(selection)
                            .clear(Cell::default().style(CellStyle::new().background(selection_background)));
                    }
                }
            }
            if focused {
                let mut rect = [PhysicalRect::default()];
                if renderer.text_range_rects(area, &request, cursor..cursor, &mut rect) != 0
                    && let Some(caret) = rect[0].intersection(area)
                {
                    renderer
                        .cells(caret)
                        .clear(Cell::default().style(CellStyle::new().background(cursor_background)));
                }
            }
            let color = if display != text { placeholder_color } else { color };
            let text = FrameText::new(display)
                .color(color)
                .attributes(attributes)
                .offset_x(offset.x)
                .offset_y(offset.y)
                .options(options);
            cx.context_mut().paint(area, &text);
        });
        response
    }
}
