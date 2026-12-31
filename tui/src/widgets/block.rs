use blit::{PhysicalRect, Sides, StrSource};

use crate::{
    Platform, Renderer,
    cell::{Cell, CellStyle},
    color::Color,
    text::{FrameText, TextAttributes, TextOptions, TextRun},
    widgets::shadow::Shadow,
};

blit::builder! {
    #[derive(Clone, Copy, Debug)]
    pub struct Block<'a> {
        new(),
        #[into]
        border: Option<Border> = None,
        #[into]
        background: Option<Color> = None,
        #[into]
        shadow: Option<Shadow> = None,
        titles: [Option<Title<'a>>; 6] = [None; 6],
    }
}

impl<'a> Block<'a> {
    pub fn title(mut self, title: Title<'a>) -> Self {
        self.titles[title.position as usize] = Some(title);
        self
    }

    /// paints the block and returns a clipped inner area inset by any borders
    pub fn begin<'ui, C>(self, mut ui: blit::Ui<'ui, C>) -> blit::Ui<'ui, C>
    where
        C: blit::Context<Scalar = i32, Platform = Platform>,
    {
        let padding = self.border.map_or(Sides::all(0), |border| Sides {
            top: i32::from(border.sides.contains(BorderSides::TOP)),
            right: i32::from(border.sides.contains(BorderSides::RIGHT)),
            bottom: i32::from(border.sides.contains(BorderSides::BOTTOM)),
            left: i32::from(border.sides.contains(BorderSides::LEFT)),
        });
        let color = self.border.map(|border| border.color).unwrap_or(Color::Reset);
        let titles = self.titles.map(|title| {
            title.map(|title| {
                let text = ui.scratch().str(title.text);
                let text = ui.platform_mut().renderer.text_run(&text);
                TitleRun {
                    text,
                    color: title.color.unwrap_or(color),
                    attributes: title.attributes,
                }
            })
        });
        if let Some(shadow) = self.shadow {
            ui.insert(shadow);
        }
        let border = self.border;
        let background = self.background;
        ui.paint(move |cx, area| {
            let renderer = &mut cx.platform_mut().renderer;
            let (width, height) = {
                let mut cells = renderer.cells(area);
                let width = cells.columns();
                let height = cells.rows();
                if let Some(background) = background {
                    cells.clear(Cell::default().style(CellStyle::new().background(background)));
                }
                if let Some(border) = border
                    && width > 0
                    && height > 0
                {
                    let style = CellStyle::new().foreground(border.color);
                    if border.sides.contains(BorderSides::TOP) {
                        for x in 0..width {
                            let edges = border_edges(border.sides, x, 0, width, height);
                            if edges != 0 {
                                cells.set_cell(x, 0, Cell::new(border_character(border.style, edges)).style(style));
                            }
                        }
                    }
                    if height > 1 && border.sides.contains(BorderSides::BOTTOM) {
                        for x in 0..width {
                            let edges = border_edges(border.sides, x, height - 1, width, height);
                            if edges != 0 {
                                cells.set_cell(
                                    x,
                                    height - 1,
                                    Cell::new(border_character(border.style, edges)).style(style),
                                );
                            }
                        }
                    }
                    for y in 1..height.saturating_sub(1) {
                        if border.sides.contains(BorderSides::LEFT) {
                            let edges = border_edges(border.sides, 0, y, width, height);
                            if edges != 0 {
                                cells.set_cell(0, y, Cell::new(border_character(border.style, edges)).style(style));
                            }
                        }
                        if width > 1 && border.sides.contains(BorderSides::RIGHT) {
                            let edges = border_edges(border.sides, width - 1, y, width, height);
                            if edges != 0 {
                                cells.set_cell(
                                    width - 1,
                                    y,
                                    Cell::new(border_character(border.style, edges)).style(style),
                                );
                            }
                        }
                    }
                }
                (width, height)
            };
            if height == 0 {
                return;
            }
            let left = usize::from(border.is_some_and(|border| border.sides.contains(BorderSides::LEFT)));
            let right = width.saturating_sub(usize::from(
                border.is_some_and(|border| border.sides.contains(BorderSides::RIGHT)),
            ));
            paint_title_row(renderer, [titles[0], titles[1], titles[2]], area.x, area.y, left, right);
            if height > 1 {
                paint_title_row(
                    renderer,
                    [titles[3], titles[4], titles[5]],
                    area.x,
                    area.y + height as i32 - 1,
                    left,
                    right,
                );
            }
        });
        let mut inner = ui.layout(()).pad(padding).into_child().ui();
        inner.clip();
        inner
    }
}

blit::builder! {
    #[derive(Clone, Copy, Debug)]
    pub struct Title<'a> {
        new(#[into] text: StrSource<'a>),
        #[into]
        color: Option<Color> = None,
        attributes: TextAttributes = TextAttributes::NONE,
        position: TitlePosition = TitlePosition::TopLeft,
    }
}

blit::builder! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Border {
        new(color: Color),
        style: BorderStyle = BorderStyle::Single,
        sides: BorderSides = BorderSides::ALL,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BorderStyle {
    #[default]
    Single,
    Rounded,
    Double,
    Heavy,
}

blit::flags! {
    pub BorderSides(u8) {
        TOP = 1 << 0,
        RIGHT = 1 << 1,
        BOTTOM = 1 << 2,
        LEFT = 1 << 3,
        ALL = Self::TOP.0 | Self::RIGHT.0 | Self::BOTTOM.0 | Self::LEFT.0,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TitlePosition {
    #[default]
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

#[derive(Clone, Copy)]
struct TitleRun {
    text: TextRun,
    color: Color,
    attributes: TextAttributes,
}

fn paint_title_row(
    renderer: &mut Renderer,
    titles: [Option<TitleRun>; 3],
    origin_x: i32,
    y: i32,
    left: usize,
    right: usize,
) {
    let available = right.saturating_sub(left);
    if available == 0 {
        return;
    }
    let mut measure = |title: TitleRun| {
        renderer
            .measure(title.text, None, TextOptions::new().max_lines(1))
            .natural
            .width as usize
    };
    let left_width = titles[0].map_or(0, &mut measure);
    let right_width = titles[2].map_or(0, &mut measure);
    let center_width = titles[1].map_or(0, &mut measure);
    let left_width = left_width.min(available.saturating_sub(right_width.min(available / 2)));
    let right_width = right_width.min(available - left_width);
    let right_start = right - right_width;
    if let Some(title) = titles[0] {
        paint_title(renderer, title, origin_x, y, left, left_width);
    }
    if let Some(title) = titles[2] {
        paint_title(renderer, title, origin_x, y, right_start, right_width);
    }
    if let Some(title) = titles[1] {
        let width = center_width.min(right_start.saturating_sub(left + left_width));
        let centered = left + (available - width) / 2;
        let start = centered.clamp(left + left_width, right_start - width);
        paint_title(renderer, title, origin_x, y, start, width);
    }
}

fn paint_title(renderer: &mut Renderer, title: TitleRun, origin_x: i32, y: i32, x: usize, width: usize) {
    if width == 0 {
        return;
    }
    let text = FrameText::new(title.text)
        .color(title.color)
        .attributes(title.attributes)
        .options(TextOptions::new().max_lines(1));
    renderer.paint_text(PhysicalRect::new(origin_x + x as i32, y, width as i32, 1), &text);
}

fn border_edges(sides: BorderSides, x: usize, y: usize, width: usize, height: usize) -> u8 {
    let mut edges = 0;
    if y == 0 && sides.contains(BorderSides::TOP) {
        edges |= u8::from(x != 0 || !sides.contains(BorderSides::LEFT)) * 8;
        edges |= u8::from(x + 1 != width || !sides.contains(BorderSides::RIGHT)) * 2;
    }
    if y + 1 == height && sides.contains(BorderSides::BOTTOM) {
        edges |= u8::from(x != 0 || !sides.contains(BorderSides::LEFT)) * 8;
        edges |= u8::from(x + 1 != width || !sides.contains(BorderSides::RIGHT)) * 2;
    }
    if x == 0 && sides.contains(BorderSides::LEFT) {
        edges |= u8::from(y != 0);
        edges |= u8::from(y + 1 != height) * 4;
    }
    if x + 1 == width && sides.contains(BorderSides::RIGHT) {
        edges |= u8::from(y != 0);
        edges |= u8::from(y + 1 != height) * 4;
    }
    edges
}

fn border_character(style: BorderStyle, edges: u8) -> char {
    const SINGLE: [char; 16] = [
        ' ', '╵', '╴', '└', '╷', '│', '┌', '├', '╶', '┘', '─', '┴', '┐', '┤', '┬', '┼',
    ];
    const DOUBLE: [char; 16] = [
        ' ', '╵', '╴', '╚', '╷', '║', '╔', '╠', '╶', '╝', '═', '╩', '╗', '╣', '╦', '╬',
    ];
    const HEAVY: [char; 16] = [
        ' ', '╹', '╺', '┗', '╻', '┃', '┏', '┣', '╸', '┛', '━', '┻', '┓', '┫', '┳', '╋',
    ];
    match style {
        BorderStyle::Rounded => match edges {
            3 => '╰',
            6 => '╭',
            9 => '╯',
            12 => '╮',
            _ => SINGLE[edges as usize],
        },
        BorderStyle::Single => SINGLE[edges as usize],
        BorderStyle::Double => DOUBLE[edges as usize],
        BorderStyle::Heavy => HEAVY[edges as usize],
    }
}
