use std::ops::Range;

use blit::{Content, Paint, PhysicalPoint, StrSource};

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

impl<C> Content<C> for Text<'_>
where
    C: blit::Context<Scalar = i32, Platform = TuiContext>,
{
    fn insert(self, ui: &mut blit::Ui<'_, C>) {
        let text = ui.scratch().str(self.text);
        let run = ui.context_mut().platform_mut().renderer.text_run(&text);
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

impl<C> Content<C> for RichText<'_>
where
    C: blit::Context<Scalar = i32, Platform = TuiContext>,
{
    fn insert(self, ui: &mut blit::Ui<'_, C>) {
        let run = ui
            .context_mut()
            .platform_mut()
            .renderer
            .rich_text(self.text, self.spans);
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

impl<C> Content<C> for FrameText
where
    C: blit::Context<Scalar = i32, Platform = TuiContext>,
{
    fn insert(self, ui: &mut blit::Ui<'_, C>) {
        let text = self.text;
        let options = self.options;
        ui.measure(move |cx, max| {
            let max_width = max.width.filter(|_| options.wrap != TextWrap::None);
            cx.platform_mut().renderer.measure(text, max_width, options)
        });
        ui.paint(move |cx, area| cx.context_mut().platform_mut().paint(area, &self));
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

blit::flags! {
    pub TextAttributes(u16) {
        BOLD = 1 << 0,
        DIM = 1 << 1,
        ITALIC = 1 << 2,
        UNDERLINE = 1 << 3,
        SLOW_BLINK = 1 << 4,
        BLINK = Self::SLOW_BLINK.0,
        RAPID_BLINK = 1 << 5,
        INVERSE = 1 << 6,
        HIDDEN = 1 << 7,
        STRIKETHROUGH = 1 << 8,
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
