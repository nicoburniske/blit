use blit::{KeyboardEvent, Sides, StrSource, Ui};
pub use blit_widget::text_input::{Edit, Response, default_keymap};

use crate::{
    Platform,
    cell::{Cell, CellStyle},
    color::Color,
    text::{FrameText, TextAttributes, TextOptions, TextRequest, TextWrap},
};

pub type State = blit_widget::text_input::State<i32>;

blit::builder! {
    /// single or multiline text editing with configurable keyboard bindings
    ///
    /// [`Self::keymap`] overrides [`default_keymap`] and receives [`Self::multiline`].
    /// return `None` to let an event bubble.
    /// the edited text lives in [`State`]
    /// only the text, selection, and caret are painted so callers draw any frame behind it
    pub struct TextInput<'a> {
        new(state: &'a mut State),
        multiline: bool = false,
        keymap: fn(KeyboardEvent<'_>, bool) -> Option<Edit> = default_keymap,
        #[into]
        placeholder: StrSource<'a> = StrSource::default(),
        #[into]
        padding: Sides<i32> = Sides::all(0),
        color: Color = Color::Reset,
        placeholder_color: Color = Color::DARK_GRAY,
        selection_background: Color = Color::BLUE,
        cursor_background: Color = Color::DARK_GRAY,
        attributes: TextAttributes = TextAttributes::NONE,
    }
}

impl TextInput<'_> {
    pub fn build<C>(self, mut ui: Ui<'_, C>) -> Response
    where
        C: blit::Context<Scalar = i32, Platform = Platform>,
    {
        let Self {
            state,
            multiline,
            keymap,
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
        let (response, text) = blit_widget::text_input::drive(
            &mut ui,
            state,
            multiline,
            keymap,
            padding,
            |platform, text| platform.renderer.text_run(text),
            |platform, run, area, offset, position| {
                let request = TextRequest::new(run).offset(offset).options(options);
                platform.renderer.offset_at_position(area, &request, position)
            },
            |platform, run, area, offset, cursor, upstream| {
                let request = TextRequest::new(run).offset(offset).options(options);
                platform.renderer.caret_rect(area, &request, cursor, upstream)
            },
            |platform, text| platform.copy = Some(text.into()),
            |_| {},
        );
        let display = if state.value().is_empty() {
            let placeholder = ui.scratch().str(placeholder);
            if placeholder.is_empty() {
                text
            } else {
                ui.platform_mut().renderer.text_run(&placeholder)
            }
        } else {
            text
        };
        let (cursor, anchor, upstream, offset) = (state.cursor, state.anchor, state.upstream, state.offset);
        let pad = padding.size();
        ui.measure(move |cx, max| {
            let max_width = max.width.filter(|_| multiline).map(|w| (w - pad.width).max(0));
            let mut intrinsic = cx.platform_mut().renderer.measure(display, max_width, options);
            intrinsic.min.width = 0;
            if multiline {
                intrinsic.min.height = 0;
            }
            blit::Intrinsic::new(intrinsic.min + pad, intrinsic.natural + pad)
        });
        ui.paint(move |cx, area| {
            let scratch = cx.scratch();
            let renderer = &mut cx.platform_mut().renderer;
            let area = area.inset(padding);
            let request = TextRequest::new(text).offset(offset).options(options);
            let (start, end) = (cursor.min(anchor), cursor.max(anchor));
            if start != end {
                let rects = renderer.range_rects(area, &request, start..end, scratch);
                for rect in &*rects {
                    if let Some(selection) = rect.intersection(area) {
                        renderer
                            .cells(selection)
                            .clear(Cell::default().style(CellStyle::new().background(selection_background)));
                    }
                }
            }
            if response.focused
                && let Some(caret) = renderer.caret_rect(area, &request, cursor, upstream).intersection(area)
            {
                renderer
                    .cells(caret)
                    .clear(Cell::default().style(CellStyle::new().background(cursor_background)));
            }
            let color = if display != text { placeholder_color } else { color };
            let text = FrameText::new(display)
                .color(color)
                .attributes(attributes)
                .offset(offset)
                .options(options);
            renderer.paint_text(area, &text);
        });
        response
    }
}
