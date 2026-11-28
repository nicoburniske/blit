use std::{
    fmt::Write as _,
    hash::{Hash, Hasher},
    io,
    mem::size_of,
};

macro_rules! uwrite {
    ($($token:tt)*) => {
        write!($($token)*).unwrap()
    };
}

pub mod cell;
mod present;

use blit::{PhysicalPoint, PhysicalRect, PhysicalSize};
use blit_util::cache::{DeferredCache, Equivalent, Scale};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::{
    color::{Color, Palette, PaletteSlot},
    image::{ImageData, ImageHandle},
    text::{Span, TextAttributes, TextLayoutRequest, TextRequest, TextRun, TextWrap},
};

const TEXT_RUN_CACHE_CAPACITY: usize = 2 * 1024 * 1024;
const TEXT_LAYOUT_CACHE_CAPACITY: usize = 4 * 1024 * 1024;

blit::builder! {
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct RendererConfig {
        new(),
        columns: u16 = 80,
        rows: u16 = 24,
        /// cell dimensions in pixels with a fallback for terminals that do not report them
        cell_size: PhysicalSize = PhysicalSize::new(8, 16),
    }
}

pub struct TuiRenderer {
    columns: usize,
    rows: usize,
    clip: PhysicalRect,
    clips: Vec<PhysicalRect>,
    cell_size: PhysicalSize,
    palette: Palette,
    text_runs: DeferredCache<RunKey, CachedRun, RunScale>,
    text_layouts: DeferredCache<LayoutKey, TextLayout, LayoutScale>,
    next_text_run: u32,
    layout_lines: Vec<Line>,
    layout_graphemes: Vec<LayoutGrapheme>,
    images: Vec<StoredImage>,
    next_image: u32,
    // placements requested by the frame being built
    kitty_placements: Vec<KittyPlacement>,
    // placements currently displayed
    presented_kitty_placements: Vec<KittyPlacement>,
    frame_cells: Cells,
    cells: Cells,
    changed: Vec<bool>,
    output: String,
    invalidated: bool,
}

impl TuiRenderer {
    pub fn new(config: RendererConfig) -> Self {
        let RendererConfig {
            columns,
            rows,
            cell_size,
        } = config;
        let columns = usize::from(columns.max(1));
        let rows = usize::from(rows.max(1));
        Self {
            columns,
            rows,
            clip: PhysicalRect::new(0, 0, columns as i32, rows as i32),
            clips: Vec::new(),
            cell_size: cell_size.max(PhysicalSize::new(1, 1)),
            palette: Palette::default(),
            text_runs: DeferredCache::new(RunScale, TEXT_RUN_CACHE_CAPACITY),
            text_layouts: DeferredCache::new(LayoutScale, TEXT_LAYOUT_CACHE_CAPACITY),
            next_text_run: 1,
            layout_lines: Vec::new(),
            layout_graphemes: Vec::new(),
            images: Vec::new(),
            next_image: 1,
            kitty_placements: Vec::new(),
            presented_kitty_placements: Vec::new(),
            frame_cells: Cells::new(columns * rows),
            cells: Cells::new(columns * rows),
            changed: vec![true; columns * rows],
            output: String::new(),
            invalidated: true,
        }
    }

    pub fn screen(&self) -> PhysicalRect {
        PhysicalRect {
            x: 0,
            y: 0,
            width: self.columns as i32,
            height: self.rows as i32,
        }
    }

    pub fn push_clip(&mut self, area: PhysicalRect) {
        self.clips.push(self.clip);
        self.clip = self.clip.intersection(area).unwrap_or_default();
    }

    pub fn pop_clip(&mut self) {
        self.clip = self.clips.pop().expect("no paint clip to pop");
    }

    pub fn cell_size(&self) -> PhysicalSize {
        self.cell_size
    }

    /// sets the terminal colors used by cell tinting and reports whether they changed
    pub fn set_palette(&mut self, palette: Palette) -> bool {
        if self.palette == palette {
            return false;
        }
        self.palette = palette;
        true
    }

    /// updates one terminal color and reports whether it changed
    pub fn set_palette_color(&mut self, slot: PaletteSlot, rgb: [u8; 3]) -> bool {
        let color = match slot {
            PaletteSlot::Foreground => &mut self.palette.foreground,
            PaletteSlot::Background => &mut self.palette.background,
            PaletteSlot::Indexed(index) => &mut self.palette.indexed[index as usize],
        };
        color.replace(rgb) != Some(rgb)
    }

    pub fn resize(&mut self, config: RendererConfig) {
        let RendererConfig {
            columns,
            rows,
            cell_size,
        } = config;
        let columns = usize::from(columns.max(1));
        let rows = usize::from(rows.max(1));
        self.cell_size = cell_size.max(PhysicalSize::new(1, 1));
        if self.columns == columns && self.rows == rows {
            return;
        }
        for glyph in &self.cells.glyph {
            if let Some((run, _)) = Glyph(*glyph).run() {
                self.text_runs.get_mut_index(run as usize).screen_references -= 1;
            }
        }
        self.columns = columns;
        self.rows = rows;
        self.clip = self.screen();
        self.clips.clear();
        self.frame_cells.resize(columns * rows);
        self.cells = Cells::new(columns * rows);
        self.changed = vec![true; columns * rows];
        self.invalidated = true;
    }

    pub fn output(&self) -> &[u8] {
        self.output.as_bytes()
    }

    pub fn clear_kitty_graphics(&mut self, output: &mut impl io::Write) -> io::Result<()> {
        for image in &mut self.images {
            if image.transmitted {
                write!(output, "\x1b_Ga=d,d=I,i={},q=2\x1b\\", image.handle.id())?;
                image.transmitted = false;
            }
        }
        self.presented_kitty_placements.clear();
        output.flush()?;
        Ok(())
    }

    pub fn plain_text(&self) -> String {
        let mut output = String::with_capacity((self.columns + 1) * self.rows);
        for row in self.cells.glyph.chunks(self.columns) {
            for glyph in row {
                Self::push_cell_text(&self.text_runs, Glyph(*glyph), &mut output);
            }
            while output.ends_with(' ') {
                output.pop();
            }
            output.push('\n');
        }
        output
    }

    pub fn create_image(&mut self, data: ImageData) -> ImageHandle {
        data.validate();
        let id = self.next_image;
        self.next_image = self.next_image.checked_add(1).expect("too many terminal images");
        let handle = ImageHandle::new(u64::from(id), data.size);
        self.images.push(StoredImage {
            handle: handle.clone(),
            pixels: data.pixels,
            format: data.format,
            transmitted: false,
        });
        handle
    }

    pub fn text_run(&mut self, text: &str) -> TextRun {
        self.rich_text(&[Span::new(text)])
    }

    pub fn rich_text(&mut self, spans: &[Span<'_>]) -> TextRun {
        let len = spans.iter().map(|span| span.text.len()).sum();
        assert!(u32::try_from(len).is_ok(), "tui text run too long");
        let (_, index) = self.text_runs.get_or_insert(RunQuery(spans), |query| {
            let mut text = String::with_capacity(len);
            let mut resolved = Vec::with_capacity(query.0.len());
            for span in query.0 {
                let start = text.len();
                text.push_str(span.text);
                resolved.push(ResolvedSpan {
                    start,
                    end: text.len(),
                    color: span.color,
                    background: span.background,
                    attributes: span.attributes,
                    remove_attributes: span.remove_attributes,
                });
            }
            (
                RunKey {
                    text: text.into_boxed_str(),
                    spans: resolved.into_boxed_slice(),
                },
                CachedRun {
                    id: TextRun(u64::from(self.next_text_run) << 32),
                    graphemes: Box::default(),
                    screen_references: 0,
                },
            )
        });
        if self.text_runs.get_index(index).id.0 as u32 == 0 {
            let slot = u32::try_from(index + 1).expect("too many tui text runs");
            self.text_runs.get_mut_index(index).id.0 |= u64::from(slot);
            self.next_text_run = self.next_text_run.checked_add(1).expect("too many tui text runs");
        }
        self.text_runs.get_index(index).id
    }

    pub fn text_offset_at_position(
        &mut self,
        area: PhysicalRect,
        request: &TextRequest,
        position: PhysicalPoint,
    ) -> usize {
        let layout_index = self.layout_text(&TextLayoutRequest {
            text: request.text,
            wrap: request.options.wrap,
            max_width: Some(area.width),
            max_lines: request.options.max_lines,
        });
        let layout = self.text_layouts.get_index(layout_index);
        if layout.lines.is_empty() {
            return 0;
        }
        let line_index = (position.y - area.y + request.offset_y)
            .clamp(0, layout.lines.len().saturating_sub(1) as i32) as usize;
        let line = layout.lines[line_index];
        let line_end = layout
            .lines
            .get(line_index + 1)
            .map_or(layout.graphemes.len(), |next| next.start);
        let target = (position.x as isize - area.x as isize + request.offset_x as isize).max(0) as usize;
        let mut column = 0;
        for grapheme in &layout.graphemes[line.start..line_end] {
            let next = column + usize::from(grapheme.width).max(1);
            if target < next {
                return grapheme.start as usize;
            }
            column = next;
        }
        line.byte_end as usize
    }

    pub fn measure_text(&mut self, request: &TextLayoutRequest) -> PhysicalSize {
        let layout = self.layout_text(request);
        let layout = self.text_layouts.get_index(layout);
        PhysicalSize {
            width: layout.width as i32,
            height: layout.lines.len() as i32,
        }
    }

    pub fn text_range_rects(
        &mut self,
        area: PhysicalRect,
        request: &TextRequest,
        range: std::ops::Range<usize>,
        out: &mut [PhysicalRect],
    ) -> usize {
        if out.is_empty() {
            return 0;
        }
        let layout_index = self.layout_text(&TextLayoutRequest {
            text: request.text,
            wrap: request.options.wrap,
            max_width: Some(area.width),
            max_lines: request.options.max_lines,
        });
        let layout = self.text_layouts.get_index(layout_index);
        if layout.lines.is_empty() {
            if range.start == range.end {
                out[0] = PhysicalRect::new(area.x - request.offset_x, area.y - request.offset_y, 1, 1);
                return 1;
            }
            return 0;
        }
        let column_at = |line_index: usize, byte_offset: usize| {
            let line = layout.lines[line_index];
            let g_end = layout
                .lines
                .get(line_index + 1)
                .map_or(layout.graphemes.len(), |next| next.start);
            layout.graphemes[line.start..g_end]
                .iter()
                .take_while(|g| (g.start as usize) < byte_offset)
                .map(|g| i32::from(g.width))
                .sum::<i32>()
        };
        if range.start == range.end {
            let byte = range.start as u32;
            let best = layout
                .lines
                .iter()
                .position(|line| byte >= line.byte_start && byte <= line.byte_end)
                .unwrap_or_else(|| {
                    layout
                        .lines
                        .iter()
                        .rposition(|line| byte > line.byte_end)
                        .unwrap_or(0)
                });
            out[0] = PhysicalRect::new(
                area.x + column_at(best, range.start) - request.offset_x,
                area.y + best as i32 - request.offset_y,
                1,
                1,
            );
            return 1;
        }
        let mut count = 0;
        for (line_index, line) in layout.lines.iter().enumerate() {
            let y = area.y + line_index as i32 - request.offset_y;
            if y < area.y || y >= area.y + area.height {
                continue;
            }
            let (start, end) = (line.byte_start as usize, line.byte_end as usize);
            if end <= range.start || start >= range.end {
                continue;
            }
            let x0 = column_at(line_index, range.start.max(start));
            let x1 = column_at(line_index, range.end.min(end));
            if x1 > x0 {
                out[count] = PhysicalRect::new(area.x + x0 - request.offset_x, y, x1 - x0, 1);
                count += 1;
                if count == out.len() {
                    break;
                }
            }
        }
        count
    }
}

struct StoredImage {
    handle: ImageHandle,
    pixels: crate::image::ImagePixels,
    format: crate::image::ImageFormat,
    transmitted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KittyPlacement {
    image: u32,
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    source_x: u32,
    source_y: u32,
    source_width: u32,
    source_height: u32,
}

// scalars use their Unicode value, bit 62 marks continuations, and bit 63 marks
// cached run references with a 31 bit run index and 32 bit grapheme index
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Glyph(u64);

impl Color {
    #[inline]
    fn packed(self) -> u32 {
        match self {
            Self::Reset => 0,
            Self::Indexed(index) => 1 | u32::from(index) << 8,
            Self::Rgb(red, green, blue) => 2 | u32::from(red) << 8 | u32::from(green) << 16 | u32::from(blue) << 24,
        }
    }

    #[inline]
    fn from_packed(packed: u32) -> Self {
        debug_assert!(matches!(packed as u8, 0..=2));
        match packed as u8 {
            1 => Self::Indexed((packed >> 8) as u8),
            2 => Self::Rgb((packed >> 8) as u8, (packed >> 16) as u8, (packed >> 24) as u8),
            _ => Self::Reset,
        }
    }
}

impl Glyph {
    const CONTINUATION: Self = Self(1 << 62);
    const SPACE: Self = Self::scalar(' ');

    const fn scalar(character: char) -> Self {
        Self(character as u64)
    }

    fn from_run(run: u32, grapheme: u32) -> Self {
        assert!(run < 1 << 31, "too many tui text runs");
        Self(1 << 63 | u64::from(run) << 32 | u64::from(grapheme))
    }

    fn run(self) -> Option<(u32, u32)> {
        (self.0 >> 63 != 0).then_some(((self.0 >> 32) as u32 & 0x7fff_ffff, self.0 as u32))
    }

    fn scalar_value(self) -> Option<char> {
        (self.0 < 1 << 62).then(|| char::from_u32(self.0 as u32).unwrap())
    }
}

struct Cells {
    glyph: Vec<u64>,
    foreground: Vec<u32>,
    background: Vec<u32>,
    attributes: Vec<u16>,
}

impl Cells {
    fn new(len: usize) -> Self {
        Self {
            glyph: vec![Glyph::SPACE.0; len],
            foreground: vec![Color::Reset.packed(); len],
            background: vec![Color::Reset.packed(); len],
            attributes: vec![TextAttributes::NONE.0; len],
        }
    }

    fn fill(
        &mut self,
        range: std::ops::Range<usize>,
        glyph: Glyph,
        foreground: Color,
        background: Color,
        attributes: TextAttributes,
    ) {
        self.glyph[range.clone()].fill(glyph.0);
        self.foreground[range.clone()].fill(foreground.packed());
        self.background[range.clone()].fill(background.packed());
        self.attributes[range].fill(attributes.0);
    }

    fn clear(&mut self) {
        self.fill(
            0..self.glyph.len(),
            Glyph::SPACE,
            Color::Reset,
            Color::Reset,
            TextAttributes::NONE,
        );
    }

    fn resize(&mut self, len: usize) {
        self.glyph.resize(len, Glyph::SPACE.0);
        self.foreground.resize(len, Color::Reset.packed());
        self.background.resize(len, Color::Reset.packed());
        self.attributes.resize(len, TextAttributes::NONE.0);
    }

    fn row_eq(&self, other: &Self, range: std::ops::Range<usize>) -> bool {
        self.glyph[range.clone()] == other.glyph[range.clone()]
            && self.foreground[range.clone()] == other.foreground[range.clone()]
            && self.background[range.clone()] == other.background[range.clone()]
            && self.attributes[range.clone()] == other.attributes[range]
    }
}

struct RunScale;

impl Scale<RunKey, CachedRun> for RunScale {
    fn weight(&self, key: &RunKey, run: &CachedRun) -> usize {
        size_of::<CachedRun>()
            + size_of::<RunKey>()
            + key.text.len()
            + run.graphemes.len() * size_of::<u32>()
            + key.spans.len() * size_of::<ResolvedSpan>()
    }
}

struct LayoutScale;

impl Scale<LayoutKey, TextLayout> for LayoutScale {
    fn weight(&self, _key: &LayoutKey, layout: &TextLayout) -> usize {
        size_of::<TextLayout>()
            + layout.lines.len() * size_of::<Line>()
            + layout.graphemes.len() * size_of::<LayoutGrapheme>()
    }
}

struct CachedRun {
    id: TextRun,
    graphemes: Box<[u32]>,
    screen_references: usize,
}

#[derive(Clone, Copy)]
struct ResolvedSpan {
    start: usize,
    end: usize,
    color: Option<Color>,
    background: Option<Color>,
    attributes: TextAttributes,
    remove_attributes: TextAttributes,
}

struct RunKey {
    text: Box<str>,
    spans: Box<[ResolvedSpan]>,
}

struct RunQuery<'a>(&'a [Span<'a>]);

fn hash_run_span(
    text: &str,
    color: Option<Color>,
    background: Option<Color>,
    attributes: TextAttributes,
    remove_attributes: TextAttributes,
    state: &mut impl Hasher,
) {
    text.hash(state);
    color.hash(state);
    background.hash(state);
    attributes.hash(state);
    remove_attributes.hash(state);
}

impl Hash for RunQuery<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.len().hash(state);
        for span in self.0 {
            hash_run_span(
                span.text,
                span.color,
                span.background,
                span.attributes,
                span.remove_attributes,
                state,
            );
        }
    }
}

impl Equivalent<RunKey> for RunQuery<'_> {
    fn equivalent(&self, key: &RunKey) -> bool {
        key.spans.len() == self.0.len()
            && key.spans.iter().zip(self.0).all(|(resolved, span)| {
                key.text[resolved.start..resolved.end] == *span.text
                    && resolved.color == span.color
                    && resolved.background == span.background
                    && resolved.attributes == span.attributes
                    && resolved.remove_attributes == span.remove_attributes
            })
    }
}

impl Hash for RunKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.spans.len().hash(state);
        for span in &self.spans {
            hash_run_span(
                &self.text[span.start..span.end],
                span.color,
                span.background,
                span.attributes,
                span.remove_attributes,
                state,
            );
        }
    }
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct LayoutKey {
    text: TextRun,
    max_columns: Option<usize>,
    max_lines: usize,
    wrap: TextWrap,
}

#[derive(Clone, Copy, Default)]
struct Line {
    start: usize,
    width: usize,
    byte_start: u32,
    byte_end: u32,
}

#[derive(Clone, Copy)]
struct LayoutGrapheme {
    start: u32,
    // scalar graphemes store a tagged char, while complex graphemes index CachedRun::graphemes
    glyph: u32,
    width: u16,
}

impl LayoutGrapheme {
    const SCALAR_TAG: u32 = 1 << 31;
    const SCALAR_VALUE: u32 = Self::SCALAR_TAG - 1;

    #[inline]
    fn scalar(self) -> Option<char> {
        (self.glyph & Self::SCALAR_TAG != 0).then(|| char::from_u32(self.glyph & Self::SCALAR_VALUE).unwrap())
    }

    #[inline]
    fn resolve(self, run: u32) -> Glyph {
        self.scalar()
            .map_or_else(|| Glyph::from_run(run, self.glyph), Glyph::scalar)
    }
}

struct TextLayout {
    lines: Box<[Line]>,
    graphemes: Box<[LayoutGrapheme]>,
    width: usize,
    truncated: bool,
}

impl TuiRenderer {
    fn cell_bounds(&self, area: PhysicalRect) -> (usize, usize, usize, usize) {
        (
            area.x.clamp(0, self.columns as i32) as usize,
            area.y.clamp(0, self.rows as i32) as usize,
            area.x.saturating_add(area.width).clamp(0, self.columns as i32) as usize,
            area.y.saturating_add(area.height).clamp(0, self.rows as i32) as usize,
        )
    }

    fn text_run_index(&self, id: TextRun) -> usize {
        let index = (id.0 as u32).checked_sub(1).expect("invalid tui text run") as usize;
        assert_eq!(self.text_runs.get_index(index).id, id, "expired text run");
        index
    }

    fn glyphs_equal(text_runs: &DeferredCache<RunKey, CachedRun, RunScale>, left: Glyph, right: Glyph) -> bool {
        if left == right {
            return true;
        }
        let (Some((left_run, left_grapheme)), Some((right_run, right_grapheme))) = (left.run(), right.run()) else {
            return false;
        };
        let left_key = text_runs.get_key_index(left_run as usize);
        let right_key = text_runs.get_key_index(right_run as usize);
        let left = text_runs.get_index(left_run as usize);
        let right = text_runs.get_index(right_run as usize);
        let left_grapheme = left_grapheme as usize;
        let right_grapheme = right_grapheme as usize;
        left_key.text[left.graphemes[left_grapheme] as usize..left.graphemes[left_grapheme + 1] as usize]
            == right_key.text[right.graphemes[right_grapheme] as usize..right.graphemes[right_grapheme + 1] as usize]
    }

    fn push_cell_text(text_runs: &DeferredCache<RunKey, CachedRun, RunScale>, glyph: Glyph, output: &mut String) {
        if let Some(character) = glyph.scalar_value() {
            output.push(character);
        } else if let Some((run, grapheme)) = glyph.run() {
            let text = &text_runs.get_key_index(run as usize).text;
            let run = text_runs.get_index(run as usize);
            let grapheme = grapheme as usize;
            output.push_str(&text[run.graphemes[grapheme] as usize..run.graphemes[grapheme + 1] as usize]);
        }
    }

    fn layout_text(&mut self, request: &TextLayoutRequest) -> usize {
        fn grapheme_width(grapheme: &str) -> Option<usize> {
            if grapheme.contains(char::is_control) {
                return None;
            }
            let width = UnicodeWidthStr::width(grapheme);
            (width != 0).then_some(width)
        }

        fn layout_glyph(grapheme: &str, run_index: usize) -> u32 {
            let mut characters = grapheme.chars();
            if let Some(character) = characters.next().filter(|_| characters.next().is_none()) {
                LayoutGrapheme::SCALAR_TAG | character as u32
            } else {
                let run_index = u32::try_from(run_index).unwrap();
                assert!(
                    run_index < LayoutGrapheme::SCALAR_TAG,
                    "tui text run has too many graphemes"
                );
                run_index
            }
        }

        fn start_line(lines: &mut Vec<Line>, grapheme: usize, byte_start: usize, limit: usize) -> bool {
            if lines.len() >= limit {
                return false;
            }
            let byte_start = byte_start as u32;
            lines.push(Line {
                start: grapheme,
                width: 0,
                byte_start,
                byte_end: byte_start,
            });
            true
        }

        let max_columns = (request.wrap != TextWrap::None)
            .then_some(request.max_width)
            .flatten()
            .map(|width| width.max(0) as usize);
        let max_lines = usize::from(request.max_lines.unwrap_or(u16::MAX)).max(1);
        let key = LayoutKey {
            text: request.text,
            max_columns,
            max_lines,
            wrap: request.wrap,
        };
        let run = self.text_run_index(request.text);
        if self.text_runs.get_index(run).graphemes.is_empty() {
            let text = &self.text_runs.get_key_index(run).text;
            let graphemes = text
                .grapheme_indices(true)
                .map(|(start, _)| u32::try_from(start).unwrap())
                .chain(std::iter::once(u32::try_from(text.len()).unwrap()))
                .collect();
            self.text_runs.update_index(run, |run| run.graphemes = graphemes);
        }
        let text = &self.text_runs.get_key_index(run).text;
        let run = self.text_runs.get_index(run);
        let run_graphemes = &run.graphemes;
        let lines = &mut self.layout_lines;
        let graphemes = &mut self.layout_graphemes;
        let (_, index) = self.text_layouts.get_or_insert(key, |key| {
            lines.clear();
            graphemes.clear();
            start_line(lines, 0, 0, max_lines);
            let mut truncated = false;
            match request.wrap {
                TextWrap::Word => {
                    let mut next_run_grapheme = 0;
                    'tokens: for (token_offset, token) in text.split_word_bound_indices() {
                        let token_end = token_offset + token.len();
                        let first_run_grapheme = next_run_grapheme;
                        while next_run_grapheme + 1 < run_graphemes.len()
                            && run_graphemes[next_run_grapheme] < token_end as u32
                        {
                            next_run_grapheme += 1;
                        }
                        let run_grapheme_range = first_run_grapheme..next_run_grapheme;
                        let whitespace = token.chars().all(char::is_whitespace);
                        let token_width = run_grapheme_range
                            .clone()
                            .filter_map(|index| {
                                grapheme_width(&text[run_graphemes[index] as usize..run_graphemes[index + 1] as usize])
                            })
                            .sum::<usize>();
                        if !whitespace
                            && lines.last().unwrap().width != 0
                            && max_columns.is_some_and(|maximum| lines.last().unwrap().width + token_width > maximum)
                        {
                            let current = lines.last_mut().unwrap();
                            while graphemes.len() != current.start
                                && if let Some(character) = graphemes.last().unwrap().scalar() {
                                    character.is_whitespace()
                                } else {
                                    let index = graphemes.last().unwrap().glyph as usize;
                                    text[run_graphemes[index] as usize..run_graphemes[index + 1] as usize]
                                        .chars()
                                        .all(char::is_whitespace)
                                }
                            {
                                let grapheme = graphemes.pop().unwrap();
                                current.width -= usize::from(grapheme.width);
                                current.byte_end = grapheme.start;
                            }
                            if !start_line(lines, graphemes.len(), token_offset, max_lines) {
                                truncated = true;
                                break;
                            }
                        }
                        for run_index in run_grapheme_range {
                            let start = run_graphemes[run_index] as usize;
                            let end = run_graphemes[run_index + 1] as usize;
                            let grapheme = &text[start..end];
                            if grapheme == "\n" || grapheme == "\r\n" {
                                if !start_line(lines, graphemes.len(), end, max_lines) {
                                    truncated = true;
                                    break 'tokens;
                                }
                                continue;
                            }
                            let Some(width) = grapheme_width(grapheme) else {
                                continue;
                            };
                            if max_columns.is_some_and(|maximum| lines.last().unwrap().width + width > maximum)
                                && lines.last().unwrap().width != 0
                            {
                                if !start_line(lines, graphemes.len(), start, max_lines) {
                                    truncated = true;
                                    break 'tokens;
                                }
                                if whitespace {
                                    continue;
                                }
                            }
                            if whitespace && lines.last().unwrap().width == 0 {
                                continue;
                            }
                            graphemes.push(LayoutGrapheme {
                                start: start as u32,
                                glyph: layout_glyph(grapheme, run_index),
                                width: u16::try_from(width).expect("tui grapheme is too wide"),
                            });
                            let current = lines.last_mut().unwrap();
                            current.width += width;
                            current.byte_end = end as u32;
                        }
                    }
                }
                TextWrap::None | TextWrap::Character => {
                    'graphemes: for (run_index, boundaries) in run_graphemes.windows(2).enumerate() {
                        let start = boundaries[0] as usize;
                        let end = boundaries[1] as usize;
                        let grapheme = &text[start..end];
                        if grapheme == "\n" || grapheme == "\r\n" {
                            if !start_line(lines, graphemes.len(), end, max_lines) {
                                truncated = true;
                                break;
                            }
                            continue;
                        }
                        let Some(width) = grapheme_width(grapheme) else {
                            continue;
                        };
                        if request.wrap == TextWrap::Character
                            && max_columns.is_some_and(|maximum| lines.last().unwrap().width + width > maximum)
                            && lines.last().unwrap().width != 0
                            && !start_line(lines, graphemes.len(), start, max_lines)
                        {
                            truncated = true;
                            break 'graphemes;
                        }
                        graphemes.push(LayoutGrapheme {
                            start: start as u32,
                            glyph: layout_glyph(grapheme, run_index),
                            width: u16::try_from(width).expect("tui grapheme is too wide"),
                        });
                        let current = lines.last_mut().unwrap();
                        current.width += width;
                        current.byte_end = end as u32;
                    }
                }
            }
            (
                key,
                TextLayout {
                    width: lines.iter().map(|line| line.width).max().unwrap_or(0),
                    lines: lines.as_slice().into(),
                    graphemes: graphemes.as_slice().into(),
                    truncated,
                },
            )
        });
        index
    }
}

fn write_color(output: &mut String, color: Color, foreground: bool) {
    match color {
        Color::Reset => output.push_str(if foreground { "39" } else { "49" }),
        Color::Indexed(index @ 0..=7) => {
            let base = if foreground { 30 } else { 40 };
            uwrite!(output, "{}", base + index);
        }
        Color::Indexed(index @ 8..=15) => {
            let base = if foreground { 90 } else { 100 };
            uwrite!(output, "{}", base + index - 8);
        }
        Color::Indexed(index) => {
            let prefix = if foreground { 38 } else { 48 };
            uwrite!(output, "{prefix};5;{index}");
        }
        Color::Rgb(red, green, blue) => {
            let prefix = if foreground { 38 } else { 48 };
            uwrite!(output, "{prefix};2;{red};{green};{blue}");
        }
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::{
        cell::{Cell as SurfaceCell, CellStyle},
        text::{FrameText, HorizontalAlign, TextOptions, TextOverflow, VerticalAlign},
    };

    fn renderer(columns: u16, rows: u16) -> TuiRenderer {
        TuiRenderer::new(RendererConfig::new().columns(columns).rows(rows))
    }

    #[test]
    fn clips_overflowing_cell_and_text_rectangles() {
        let mut renderer = renderer(4, 1);
        let screen = renderer.screen();
        let offscreen = PhysicalRect::new(i32::MAX - 5, i32::MAX - 5, 10, 10);
        let clip = PhysicalRect::new(1, 0, i32::MAX, i32::MAX);
        let text = renderer.text_run("abcd");
        renderer.begin_frame();
        renderer.push_clip(screen);
        for (area, clip) in [(offscreen, screen), (screen, offscreen), (screen, clip)] {
            renderer.push_clip(clip);
            renderer.cells(area).clear(SurfaceCell::new('x'));
            renderer.paint_text(area, &FrameText::new(text));
            renderer.pop_clip();
        }
        renderer.pop_clip();
        renderer.end_frame();
        assert_eq!(renderer.plain_text(), " bcd\n");

        renderer.push_clip(offscreen);
        renderer.begin_frame();
        renderer.paint_text(screen, &FrameText::new(text));
        renderer.end_frame();
        assert_eq!(renderer.plain_text(), "abcd\n");
    }

    #[test]
    fn tint_preserves_text_and_blends_terminal_colors() {
        let mut renderer = renderer(5, 1);
        let screen = renderer.screen();
        let mut palette = Palette::default();
        palette.indexed[1] = Some([200, 100, 50]);
        palette.foreground = Some([100, 80, 60]);
        palette.background = Some([20, 40, 60]);
        renderer.set_palette(palette);

        for frame in 0..3 {
            renderer.begin_frame();
            renderer.cells(screen).write(
                0,
                0,
                "A界e\u{301}B",
                CellStyle::new().foreground(Color::RED).attributes(TextAttributes::BOLD),
            );
            renderer.cells(screen).tint([255, 0, 0], 0);
            assert_eq!(renderer.frame_cells.foreground[0], Color::RED.packed());
            if frame < 2 {
                renderer.cells(screen).tint([0, 0, 0], 128);
                assert!(
                    renderer
                        .frame_cells
                        .foreground
                        .iter()
                        .all(|color| { *color == Color::Rgb(100, 50, 25).packed() })
                );
                assert!(
                    renderer
                        .frame_cells
                        .background
                        .iter()
                        .all(|color| { *color == Color::Rgb(10, 20, 30).packed() })
                );
                renderer.push_clip(PhysicalRect::new(3, 0, 1, 1));
                renderer.cells(screen).tint([0, 0, 0], 128);
                renderer.pop_clip();
                assert_eq!(renderer.frame_cells.foreground[3], Color::Rgb(50, 25, 12).packed());
            }
            renderer.end_frame();
            assert_eq!(renderer.plain_text(), "A界e\u{301}B\n");
            assert!(
                renderer
                    .cells
                    .attributes
                    .iter()
                    .all(|attributes| { *attributes == TextAttributes::BOLD.0 })
            );
            assert_eq!(renderer.output().is_empty(), frame == 1);
        }

        renderer.begin_frame();
        renderer.cells(screen).write(0, 0, "X", CellStyle::new());
        renderer.cells(screen).tint([0, 0, 0], 128);
        assert_eq!(renderer.frame_cells.foreground[0], Color::Rgb(50, 40, 30).packed());
        renderer.cells(screen).tint([3, 5, 7], 255);
        assert_eq!(renderer.frame_cells.foreground[0], Color::Rgb(3, 5, 7).packed());
        assert_eq!(renderer.frame_cells.background[0], Color::Rgb(3, 5, 7).packed());
    }

    #[test]
    fn tint_leaves_partially_clipped_glyphs_unchanged() {
        let mut renderer = renderer(4, 1);
        let screen = renderer.screen();
        renderer.begin_frame();
        renderer.cells(screen).write(0, 0, "界界", CellStyle::new());
        renderer.push_clip(PhysicalRect::new(1, 0, 2, 1));
        renderer.cells(screen).tint([0, 0, 0], 255);
        renderer.pop_clip();
        assert!(
            renderer
                .frame_cells
                .foreground
                .iter()
                .all(|color| *color == Color::Reset.packed())
        );
        assert!(
            renderer
                .frame_cells
                .background
                .iter()
                .all(|color| *color == Color::Reset.packed())
        );
    }

    #[test]
    fn tint_preserves_unknown_colors() {
        let mut renderer = renderer(1, 1);
        let screen = renderer.screen();
        renderer.begin_frame();
        renderer
            .cells(screen)
            .write(0, 0, "x", CellStyle::new().foreground(Color::RED));
        renderer.cells(screen).tint([0, 0, 0], 150);
        assert_eq!(renderer.frame_cells.foreground[0], Color::RED.packed());
        assert_eq!(renderer.frame_cells.background[0], Color::Reset.packed());
    }

    #[test]
    fn direct_cells_are_frame_local_and_diffed() {
        let mut renderer = renderer(5, 2);
        let area = renderer.screen();
        renderer.begin_frame();
        renderer
            .cells(area)
            .write(0, 0, "hello", CellStyle::new().foreground(Color::GREEN));
        renderer.end_frame();
        assert_eq!(renderer.plain_text(), "hello\n\n");
        assert!(!renderer.output().is_empty());

        renderer.begin_frame();
        renderer
            .cells(area)
            .write(0, 0, "hello", CellStyle::new().foreground(Color::GREEN));
        renderer.end_frame();
        assert!(renderer.output().is_empty());

        renderer.begin_frame();
        renderer.cells(area).set_cell(1, 1, SurfaceCell::new('x'));
        renderer.end_frame();
        assert_eq!(renderer.plain_text(), "\n x\n");
    }

    #[test]
    fn direct_cells_support_graphemes_and_wide_overwrites() {
        let mut renderer = renderer(8, 1);
        let area = renderer.screen();
        let text = "e\u{301}界👍🏽";
        let family = "👨‍👩‍👧";

        renderer.begin_frame();
        {
            let mut cells = renderer.cells(area);
            cells.write(0, 0, text, CellStyle::new());
            cells.write(5, 0, family, CellStyle::new());
        }
        renderer.end_frame();
        assert_eq!(renderer.plain_text(), format!("{text}{family}\n"));

        renderer.begin_frame();
        {
            let mut cells = renderer.cells(area);
            cells.write(0, 0, text, CellStyle::new());
            cells.write(5, 0, family, CellStyle::new());
        }
        renderer.end_frame();
        assert!(renderer.output().is_empty());

        renderer.begin_frame();
        renderer.cells(area).write(0, 0, "👨‍👩‍👧x", CellStyle::new());
        renderer.end_frame();
        renderer.begin_frame();
        renderer.cells(area).write(0, 0, "👨‍👩‍👧y", CellStyle::new());
        renderer.end_frame();
        assert!(!renderer.changed[0]);
        assert!(!renderer.changed[1]);
        assert!(renderer.changed[2]);

        renderer.begin_frame();
        {
            let mut cells = renderer.cells(area);
            cells.write(0, 0, "界", CellStyle::new());
            cells.set_cell(1, 0, SurfaceCell::new('x'));
        }
        renderer.end_frame();
        assert_eq!(renderer.plain_text(), " x\n");

        renderer.begin_frame();
        {
            let mut cells = renderer.cells(area);
            cells.write(0, 0, "界", CellStyle::new());
            cells.set_cell(
                1,
                0,
                SurfaceCell::default().style(CellStyle::new().background(Color::RED)),
            );
        }
        renderer.end_frame();
        assert_eq!(renderer.plain_text(), "\n");
        assert_eq!(renderer.cells.background[1], Color::RED.packed());

        renderer.begin_frame();
        renderer.cells(area).write(0, 0, "界", CellStyle::new());
        renderer
            .cells(PhysicalRect::new(1, 0, 1, 1))
            .clear(SurfaceCell::default().style(CellStyle::new().background(Color::GREEN)));
        renderer.end_frame();
        assert_eq!(renderer.plain_text(), "\n");
        assert_eq!(renderer.cells.background[1], Color::GREEN.packed());

        renderer.begin_frame();
        renderer.cells(area).write(7, 0, "界", CellStyle::new());
        renderer.end_frame();
        assert_eq!(renderer.plain_text(), "\n");

        renderer.begin_frame();
        renderer.cells(area).set_cell(0, 0, SurfaceCell::new('界'));
        renderer.end_frame();
        assert_eq!(renderer.plain_text(), "界\n");

        renderer.begin_frame();
        renderer.cells(area).set_cell(0, 0, SurfaceCell::new('a'));
        renderer.end_frame();
        assert_eq!(renderer.plain_text(), "a\n");
        assert!(String::from_utf8_lossy(renderer.output()).contains("a "));
    }

    #[test]
    fn text_alignment_preserves_span_styles() {
        let mut renderer = renderer(7, 3);
        let spans = [
            Span::new("err")
                .color(Color::RED)
                .background(Color::BLUE)
                .attributes(TextAttributes::BOLD)
                .remove_attributes(TextAttributes::ITALIC),
            Span::new("or").attributes(TextAttributes::RAPID_BLINK),
        ];
        let text = renderer.rich_text(&spans);
        assert_eq!(renderer.rich_text(&spans), text);
        let area = PhysicalRect::new(0, 0, 5, 3);
        renderer.begin_frame();
        renderer.paint_text(
            area,
            &FrameText::new(text)
                .color(Color::WHITE)
                .attributes(TextAttributes::ITALIC)
                .options(
                    TextOptions::new()
                        .horizontal_align(HorizontalAlign::Center)
                        .vertical_align(VerticalAlign::Center),
                ),
        );
        renderer.end_frame();

        let start = renderer.columns;
        assert!((start..start + 3).all(|index| {
            renderer.cells.foreground[index] == Color::RED.packed()
                && renderer.cells.background[index] == Color::BLUE.packed()
                && renderer.cells.attributes[index] == TextAttributes::BOLD.0
        }));
        assert!((start + 3..start + 5).all(|index| {
            renderer.cells.foreground[index] == Color::WHITE.packed()
                && renderer.cells.background[index] == Color::Reset.packed()
                && renderer.cells.attributes[index] == (TextAttributes::ITALIC | TextAttributes::RAPID_BLINK).0
        }));
        assert!(String::from_utf8_lossy(renderer.output()).contains(";6"));
    }

    #[test]
    fn ellipsis_follows_last_line_overflow_and_style() {
        let mut renderer = renderer(4, 2);
        let screen = renderer.screen();
        let overflow = TextOptions::new().overflow(TextOverflow::Ellipsis);
        let text = renderer.text_run("abcdef\nx");
        renderer.begin_frame();
        renderer.paint_text(screen, &FrameText::new(text).options(overflow));
        renderer.end_frame();
        assert_eq!(renderer.plain_text(), "abcd\nx\n");

        let text = renderer.rich_text(&[Span::new("abcdef").color(Color::RED)]);
        renderer.begin_frame();
        renderer.paint_text(screen, &FrameText::new(text).options(overflow));
        renderer.end_frame();
        assert_eq!(renderer.plain_text(), "abc…\n\n");
        assert_eq!(renderer.cells.foreground[3], Color::RED.packed());
    }

    #[test]
    fn text_cache_pins_presented_runs() {
        let mut renderer = renderer(1, 1);
        let area = renderer.screen();
        let text = renderer.text_run("x");
        renderer.begin_frame();
        renderer.paint_text(area, &FrameText::new(text));
        renderer.end_frame();

        renderer.text_run(&"y".repeat(TEXT_RUN_CACHE_CAPACITY));
        renderer.begin_frame();
        renderer.paint_text(area, &FrameText::new(text));
        renderer.end_frame();

        assert_eq!(renderer.plain_text(), "x\n");
    }

    #[test]
    fn word_wrap_and_layouts_are_cached() {
        let mut renderer = renderer(20, 4);
        let text = renderer.text_run("hello world");
        assert_eq!(renderer.text_run("hello world"), text);
        let request = TextLayoutRequest {
            text,
            wrap: TextWrap::Word,
            max_width: Some(7),
            max_lines: None,
        };
        let layout = renderer.layout_text(&request);
        assert_eq!(renderer.layout_text(&request), layout);
        let layout = renderer.text_layouts.get_index(layout);
        assert_eq!(layout.lines.len(), 2);
        assert_eq!(layout.lines[0].width, 5);
        assert_eq!(layout.lines[1].width, 5);
    }
}
