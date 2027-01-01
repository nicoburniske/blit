use blit::{Context, HasFrameStore, KeyboardEvent, LogicalRect, Sides, StrSource};
use blit_gui::{
    HasText, Paint,
    color::Color,
    rectangle::{self, Rectangle},
    text::{self, FrameText, TextOptions, TextRequest, TextStyle, TextWrap, VerticalAlign},
};
pub use blit_widget::text_input::{Edit, Response, default_keymap};

use crate::Platform;

pub type State = blit_widget::text_input::State<f32>;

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
        style: TextStyle<'a> = TextStyle::new(),
        #[into]
        padding: Sides<f32> = Sides::all(0.0),
        #[into]
        placeholder: StrSource<'a> = StrSource::default(),
        placeholder_color: Color = Color::GRAY,
        selection_background: Color = Color::rgba(64, 128, 255, 128),
        cursor_background: Color = Color::BLACK,
    }
}

impl TextInput<'_> {
    pub fn build<C, G>(self, mut ui: blit::Ui<'_, C>) -> Response
    where
        C: Context<Scalar = f32, Platform = Platform<G>>,
        G: HasFrameStore + HasText,
        G: Paint<rectangle::FrameRectangle> + Paint<text::FrameText>,
    {
        let Self {
            state,
            multiline,
            keymap,
            style,
            padding,
            placeholder,
            placeholder_color,
            selection_background,
            cursor_background,
        } = self;
        let options = if multiline {
            TextOptions::new().wrap(TextWrap::Word)
        } else {
            TextOptions::new().max_lines(1).vertical_align(VerticalAlign::Center)
        };
        let (response, text) = blit_widget::text_input::drive(
            &mut ui,
            state,
            multiline,
            keymap,
            padding,
            |platform, text| platform.text().text_run(text, style),
            |platform, run, area, offset, position| {
                let request = TextRequest::new(run).offset(offset).options(options);
                platform.text().offset_at_position(area, &request, position)
            },
            |platform, run, area, offset, cursor, upstream| {
                let request = TextRequest::new(run).offset(offset).options(options);
                platform.text().caret_rect(area, &request, cursor, upstream)
            },
            |platform, text| platform.copy = Some(text.into()),
            |platform| platform.paste = true,
        );
        let (display, color) = if state.value().is_empty() {
            let placeholder = ui.scratch().str(placeholder);
            if placeholder.is_empty() {
                (text, style.color)
            } else {
                (
                    ui.platform_mut().text().text_run(&placeholder, style),
                    placeholder_color,
                )
            }
        } else {
            (text, style.color)
        };
        let (cursor, anchor, upstream, offset) = (state.cursor, state.anchor, state.upstream, state.offset);
        let pad = padding.size();
        ui.measure(move |cx, max| {
            let max_width = max.width.filter(|_| multiline).map(|w| (w - pad.width).max(0.0));
            let mut intrinsic = cx.platform_mut().text().measure(display, max_width, options);
            intrinsic.min.width = 0.0;
            if multiline {
                intrinsic.min.height = 0.0;
            }
            blit::Intrinsic::new(intrinsic.min + pad, intrinsic.natural + pad)
        });
        ui.paint(move |cx, area| {
            let scratch = cx.scratch();
            let platform = cx.platform_mut();
            let area = area.inset(padding);
            let request = TextRequest::new(text).offset(offset).options(options);
            let (start, end) = (cursor.min(anchor), cursor.max(anchor));
            if start != end {
                let rects = platform.text().range_rects(area, &request, start..end, scratch);
                for rect in &*rects {
                    if let Some(selection) = rect.intersection(area) {
                        Rectangle::new()
                            .background(selection_background)
                            .paint(selection, platform);
                    }
                }
            }
            if response.focused {
                let caret = platform.text().caret_rect(area, &request, cursor, upstream);
                if let Some(caret) = LogicalRect::new(caret.x, caret.y, 1.0, caret.height).intersection(area) {
                    Rectangle::new().background(cursor_background).paint(caret, platform);
                }
            }
            let colors = platform.store_mut().slice_from(&[color]);
            let text = FrameText::new(display, colors).offset(offset).options(options);
            platform.paint(area, &text);
        });
        response
    }
}
