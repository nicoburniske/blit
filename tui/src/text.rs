use std::ops::{BitOr, BitOrAssign, Range};

use blit::{Paint, PhysicalPoint, StrSource, Widget, state};

use crate::{TuiContext, color::Color};

//
// widgets
//

blit::builder! {
    /// text from borrowed strings or formatting arguments
    #[derive(Clone, Copy, Debug)]
    pub struct Text<'a> {
        new(#[into] text: StrSource<'a>),
        color: Color = Color::Reset,
        attributes: TextAttributes = TextAttributes::NONE,
        offset: PhysicalPoint = PhysicalPoint::new(0, 0),
        options: TextOptions = TextOptions::new(),
    }
}

impl<C> Widget<C, state::Insert> for Text<'_>
where
    C: Paint<FrameText, Scalar = i32> + AsMut<TuiContext>,
{
    type Response = ();

    fn build(self, mut ui: blit::Ui<'_, C, state::Insert>) {
        let text = ui.scratch().str(self.text);
        let run = ui.context_mut().as_mut().renderer.text_run(&text);
        ui.insert(
            FrameText::new(run)
                .color(self.color)
                .attributes(self.attributes)
                .offset(self.offset)
                .options(self.options),
        );
    }
}

blit::builder! {
    /// text partitioned by ordered, contiguous spans
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct RichText<'a> {
        new(text: &'a str, spans: &'a [Span]),
        color: Color = Color::Reset,
        attributes: TextAttributes = TextAttributes::NONE,
        offset: PhysicalPoint = PhysicalPoint::new(0, 0),
        options: TextOptions = TextOptions::new(),
    }
}

impl<C> Widget<C, state::Insert> for RichText<'_>
where
    C: Paint<FrameText, Scalar = i32> + AsMut<TuiContext>,
{
    type Response = ();

    fn build(self, mut ui: blit::Ui<'_, C, state::Insert>) {
        let run = ui.context_mut().as_mut().renderer.rich_text(self.text, self.spans);
        ui.insert(
            FrameText::new(run)
                .color(self.color)
                .attributes(self.attributes)
                .offset(self.offset)
                .options(self.options),
        );
    }
}

//
// painting
//

blit::builder! {
    /// resolved text painted into terminal cells
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct FrameText {
        new(text: TextRun),
        color: Color = Color::Reset,
        attributes: TextAttributes = TextAttributes::NONE,
        offset: PhysicalPoint = PhysicalPoint::new(0, 0),
        options: TextOptions = TextOptions::new(),
    }
}

impl<C> Widget<C, state::Insert> for FrameText
where
    C: Paint<Self, Scalar = i32> + AsMut<TuiContext>,
{
    type Response = ();

    fn build(self, mut ui: blit::Ui<'_, C, state::Insert>) {
        let text = self.text;
        let options = self.options;
        ui.measure(move |cx, constraints| {
            let max_width =
                (options.wrap != TextWrap::None && constraints.max.width != i32::MAX).then_some(constraints.max.width);
            cx.as_mut().renderer.measure(text, max_width, options)
        });
        ui.paint(move |cx, area| cx.context_mut().paint(area, &self));
    }
}

impl FrameText {
    /// placement used for text queries
    pub fn request(&self) -> TextRequest {
        TextRequest::new(self.text).offset(self.offset).options(self.options)
    }
}

//
// text system
//

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TextRun(pub u64);

blit::builder! {
    /// placed text for text queries such as cursor and hit testing
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct TextRequest {
        new(text: TextRun),
        offset: PhysicalPoint = PhysicalPoint::new(0, 0),
        options: TextOptions = TextOptions::new(),
    }
}

//
// style
//

blit::builder! {
    /// style overrides for a rich text span
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct SpanStyle {
        new(),
        #[into]
        color: Option<Color> = None,
        #[into]
        background: Option<Color> = None,
        attributes: TextAttributes = TextAttributes::NONE,
        remove_attributes: TextAttributes = TextAttributes::NONE,
    }
}

blit::builder! {
    /// a styled byte range within a rich text string
    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    pub struct Span {
        new(range: Range<usize>),
        style: SpanStyle = SpanStyle::new(),
    }
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TextAttributes(pub u16);

impl TextAttributes {
    pub const NONE: Self = Self(0);
    pub const BOLD: Self = Self(1 << 0);
    pub const DIM: Self = Self(1 << 1);
    pub const ITALIC: Self = Self(1 << 2);
    pub const UNDERLINE: Self = Self(1 << 3);
    pub const SLOW_BLINK: Self = Self(1 << 4);
    pub const BLINK: Self = Self::SLOW_BLINK;
    pub const RAPID_BLINK: Self = Self(1 << 5);
    pub const INVERSE: Self = Self(1 << 6);
    pub const HIDDEN: Self = Self(1 << 7);
    pub const STRIKETHROUGH: Self = Self(1 << 8);

    pub const fn contains(self, attributes: Self) -> bool {
        self.0 & attributes.0 == attributes.0
    }

    pub fn set(&mut self, attributes: Self, enabled: bool) {
        if enabled {
            self.0 |= attributes.0;
        } else {
            self.0 &= !attributes.0;
        }
    }
}

impl BitOr for TextAttributes {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for TextAttributes {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

//
// options
//

blit::builder! {
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct TextOptions {
        new(),
        #[into]
        max_lines: Option<u16> = None,
        wrap: TextWrap = TextWrap::None,
        overflow: TextOverflow = TextOverflow::Clip,
        horizontal_align: HorizontalAlign = HorizontalAlign::Left,
        vertical_align: VerticalAlign = VerticalAlign::Top,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextOverflow {
    #[default]
    Clip,
    Ellipsis,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextWrap {
    #[default]
    None,
    Word,
    Character,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HorizontalAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VerticalAlign {
    #[default]
    Top,
    Center,
    Bottom,
}
