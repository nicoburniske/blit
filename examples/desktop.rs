use blit::{Axis, Constraints, Easing, Fit, LogicalRect, Sides, Size, StrSource, Tween};
use blit_demo::{CanvasConfig, CanvasLayout, ITEMS, ItemSizing, ScrollDemo, Transition, board, select};
#[cfg(not(feature = "wgpu"))]
use blit_desktop::cpu;
#[cfg(feature = "wgpu")]
use blit_desktop::wgpu;
use blit_desktop::{
    Application,
    winit::{dpi::LogicalSize, window::WindowAttributes},
};
use blit_gui::{
    color::Color,
    mesh::{Mesh, MeshVertex},
    rectangle::Rectangle,
    style::{Border, GradientStop, LinearGradient},
    text::{
        FontId, FontStyle, HorizontalAlign, RichText, Span, SpanStyle, Text, TextOptions, TextOverflow, TextStyle,
        TextWrap, VerticalAlign,
    },
};
use blit_gui_widget::{
    interact,
    layout::{Align, Justify, Sizing, absolute, absolute::Anchor, flex, grid, wrap},
    popover::{Popover, PopoverClose},
    resize::{Resize, ResizeEdge, ResizeState},
    scroll::{Scroll, ScrollBar, ScrollList, ScrollListState, ScrollState},
    split::{Split, SplitParts, SplitState},
    text_input::{TextInput, TextInputState},
};
use blit_text_parley::parley::{FontFamilyName, fontique::Blob};

fn main() {
    let mut text = blit_text_parley::Backend::default();
    let mut families = Vec::new();
    for entry in std::fs::read_dir(std::path::Path::new(env!("BLIT_TEST_FONT")).with_file_name("")).unwrap() {
        let Ok(data) = std::fs::read(entry.unwrap().path()) else {
            continue;
        };
        for (id, _) in text
            .fonts
            .collection
            .register_fonts(Blob::new(std::sync::Arc::new(data)), None)
        {
            if let Some(name) = text.fonts.collection.family_name(id) {
                families.push(FontFamilyName::Named(name.to_owned().into()));
            }
        }
    }
    families.push(FontFamilyName::named("Noto Color Emoji"));
    families.push(FontFamilyName::named("Apple Color Emoji"));
    let text = text.font(FontId::default(), families);
    blit_desktop::run(
        WindowAttributes::default()
            .with_title("blit / demo")
            .with_inner_size(LogicalSize::new(1120, 800)),
        |_, _, window| {
            #[cfg(not(feature = "wgpu"))]
            let graphics = cpu::Backend::new(window.clone(), text, cpu::Config::default())?;
            #[cfg(feature = "wgpu")]
            let graphics = wgpu::Backend::new(window.clone(), text, wgpu::Config::default())?;
            let mut context = DesktopContext::new(window, graphics);
            context.profiler.set_enabled(true);
            Ok((App::default(), context))
        },
    )
    .unwrap();
}

#[cfg(not(feature = "wgpu"))]
type DesktopContext = blit_desktop::DesktopContext<cpu::Backend>;
#[cfg(feature = "wgpu")]
type DesktopContext = blit_desktop::DesktopContext<wgpu::Backend>;
type Ui<'a> = blit::Ui<'a, DesktopContext>;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Layout,
    Text,
    Scroll,
    Graphics,
    Drag,
}

struct App {
    page: Page,
    layout: LayoutPage,
    text: TextPage,
    scroll: ScrollPage,
    graphics: graphics::View,
    drag: DragPage,
    settings: bool,
    performance: bool,
    show_performance: bool,
}

impl Default for App {
    fn default() -> Self {
        Self {
            page: Page::default(),
            layout: LayoutPage::default(),
            text: TextPage::default(),
            scroll: ScrollPage::default(),
            graphics: graphics::View::default(),
            drag: DragPage::default(),
            settings: false,
            performance: false,
            show_performance: true,
        }
    }
}

impl Application for App {
    type Input = ();
    #[cfg(not(feature = "wgpu"))]
    type Graphics = cpu::Backend;
    #[cfg(feature = "wgpu")]
    type Graphics = wgpu::Backend;
    type Context = DesktopContext;

    fn input(&mut self, _: Self::Input) {}

    fn build(&mut self, ui: Ui<'_>) {
        let mut root = ui.layout(flex::column().gap(sz::SM).align(Align::Stretch)).pad(sz::XL);
        root.insert(Rectangle::new().background(colors::BACKGROUND));
        {
            let mut masthead = root.child().layout(flex::row().gap(3.0).align(Align::Start));
            masthead
                .child()
                .insert(Text::new("blit.").style(TextStyle::new().size(40.0).weight(700).color(colors::TEXT)));
            #[cfg(not(feature = "wgpu"))]
            let backend = "CPU";
            #[cfg(feature = "wgpu")]
            let backend = "GPU";
            let mut badge = masthead.child().layout(flex::column()).pad(Sides::new().top(6.0));
            badge
                .child()
                .insert(Text::new(backend).style(TextStyle::new().size(sz::SM).color(colors::ACCENT)));
        }
        {
            let mut header = root
                .child()
                .layout(flex::row().gap(sz::XS).align(Align::Center))
                .pad(sz::XXS);
            header.insert(panel());
            select(
                header.child().ui(),
                &mut self.page,
                &[
                    ("01 layout", Page::Layout),
                    ("02 text", Page::Text),
                    ("03 scroll", Page::Scroll),
                    ("04 graphics", Page::Graphics),
                    ("05 drag & drop", Page::Drag),
                ],
                flex::row().gap(sz::XS),
                draw_button,
            );
            header.child().item(flex::item().grow()).insert(());
            let settings_id = {
                let mut trigger = header.child().ui();
                let id = trigger.id();
                let press = trigger.interact(interact::press());
                if press.hovered {
                    self.settings = true;
                }
                draw_button(trigger, "settings", self.settings, press);
                id
            };
            if let Some(ui) = Popover::new(&mut self.settings, settings_id)
                .target_anchor(Anchor::BottomRight)
                .child_anchor(Anchor::TopRight)
                .y(sz::XXS)
                .close(PopoverClose::Exit)
                .begin(header.child().ui())
            {
                let mut popup = ui.layout(flex::column().gap(sz::SM)).pad(sz::MD);
                popup.insert(
                    blit_gui::shadow::Shadow::new(Color::rgba(0, 0, 0, 96))
                        .radius(sz::RADIUS_PANEL)
                        .offset(blit::LogicalPoint::new(0.0, 4.0))
                        .blur(12.0),
                );
                popup.insert(
                    Rectangle::new()
                        .background(LinearGradient::new(&colors::SURFACE_RAISED).angle(90.0))
                        .border(Border::new(sz::BORDER, LinearGradient::new(&colors::RIM).angle(90.0)))
                        .radius(sz::RADIUS_PANEL),
                );
                if button(popup.child().ui(), "Show performance", self.show_performance) {
                    self.show_performance = !self.show_performance;
                }
                if button(popup.child().ui(), "Reset", false) {
                    *self = Self::default();
                }
                if button(popup.child().ui(), "Quit", false) {
                    popup.context_mut().quit = true;
                }
            }
        }
        match self.page {
            Page::Layout => self.layout.build(root.child().item(flex::item().grow()).ui()),
            Page::Text => self.text.build(root.child().item(flex::item().grow()).ui()),
            Page::Scroll => self.scroll.build(root.child().item(flex::item().grow()).ui()),
            Page::Graphics => self.graphics.build(root.child().item(flex::item().grow()).ui()),
            Page::Drag => self.drag.build(root.child().item(flex::item().grow()).ui()),
        }
        root.context_mut().profiler.set_enabled(self.show_performance);
        if self.show_performance {
            let text_style = TextStyle::new().size(sz::SM);
            let badge_id = {
                let mut trigger = root.child().place(
                    blit::Id::ROOT,
                    absolute::place()
                        .target_anchor(Anchor::BottomRight)
                        .child_anchor(Anchor::BottomRight)
                        .x(-sz::LG)
                        .y(-sz::LG),
                );
                let id = trigger.id();
                let press = trigger.interact(interact::press());
                if press.activated {
                    self.performance = !self.performance;
                }
                let fps = trigger.context().profiler.fps();
                let latest = trigger.context().profiler.total().latest;
                let mut badge = trigger
                    .layout(flex::row().gap(sz::XS).align(Align::Center))
                    .pad(Sides::xy(sz::SM, sz::XS));
                badge.insert(
                    blit_gui::shadow::Shadow::new(Color::rgba(0, 0, 0, 96))
                        .radius(sz::RADIUS_INNER)
                        .offset(blit::LogicalPoint::new(0.0, 3.0))
                        .blur(10.0),
                );
                let fill = if press.hovered || self.performance {
                    &colors::BUTTON_HOVER
                } else {
                    &colors::BUTTON
                };
                let border = if self.performance {
                    Border::new(sz::BORDER, colors::ACCENT)
                } else {
                    Border::new(sz::BORDER, LinearGradient::new(&colors::RIM).angle(90.0))
                };
                badge.insert(
                    Rectangle::new()
                        .background(LinearGradient::new(fill).angle(if press.active { 270.0 } else { 90.0 }))
                        .border(border)
                        .radius(sz::RADIUS_INNER),
                );
                badge
                    .child()
                    .item(flex::item().width(6.0).height(6.0))
                    .insert(Rectangle::new().background(colors::ACCENT).radius(3.0));
                let scratch = badge.scratch();
                let fps = fps.map(|fps| scratch.fmt(format_args!("{fps:03.0}")));
                let total = latest.map(|total| scratch.fmt(format_args!("{:5.2}", total.as_secs_f64() * 1000.0)));
                badge.child().insert(
                    Text::new(fps.as_deref().unwrap_or("---"))
                        .style(text_style.weight(600).color(colors::TEXT)),
                );
                badge
                    .child()
                    .insert(Text::new("fps").style(text_style.color(colors::TEXT_DIM)));
                badge
                    .child()
                    .item(flex::item().width(1.0).height(12.0))
                    .insert(Rectangle::new().background(LinearGradient::new(&colors::RIM).angle(90.0)));
                badge.child().insert(
                    Text::new(total.as_deref().unwrap_or("   --"))
                        .style(text_style.weight(600).color(colors::TEXT)),
                );
                badge
                    .child()
                    .insert(Text::new("ms").style(text_style.color(colors::TEXT_DIM)));
                id
            };
            if let Some(ui) = Popover::new(&mut self.performance, badge_id)
                .target_anchor(Anchor::TopRight)
                .child_anchor(Anchor::BottomRight)
                .y(-sz::XS)
                .close(PopoverClose::Manual)
                .begin(root.child().ui())
            {
                let dim = text_style.color(colors::TEXT_DIM);
                let bright = text_style.color(colors::TEXT);
                let right = TextOptions::new().horizontal_align(HorizontalAlign::Right);

                let mut bars = ui.scratch().alloc(300);
                bars.extend(
                    ui.context()
                        .profiler
                        .graph(None, 300)
                        .map(|duration| duration.as_secs_f32() * 1000.0),
                );
                let scale = bars.iter().copied().fold(33.4_f32, f32::max);

                let mut popup = ui.layout(flex::column().gap(sz::SM)).pad(sz::MD);
                popup.insert(
                    blit_gui::shadow::Shadow::new(Color::rgba(0, 0, 0, 112))
                        .radius(sz::RADIUS_PANEL)
                        .offset(blit::LogicalPoint::new(0.0, 4.0))
                        .blur(14.0),
                );
                popup.insert(panel());

                {
                    let mut table = popup.child().layout(grid::new(3).column_gap(18.0).row_gap(4.0));
                    table.child().insert(Text::new("stage").style(dim));
                    table
                        .child()
                        .insert(Text::new("avg (ms)").style(bright).options(right));
                    table.child().insert(Text::new("p99 (ms)").style(bright).options(right));
                    for index in 0..=table.context().profiler.stages().len() {
                        let (name, stats) = match index {
                            0 => ("total", table.context().profiler.total()),
                            i => {
                                let stage = table.context().profiler.stages()[i - 1];
                                (stage.name, stage.stats)
                            }
                        };
                        table.child().insert(Text::new(name).style(dim));
                        for value in [stats.average, stats.p99] {
                            if let Some(d) = value {
                                table.child().insert(
                                    Text::new(format_args!("{:.2}", d.as_secs_f64() * 1000.0))
                                        .style(bright)
                                        .options(right),
                                );
                            } else {
                                table.child().insert(Text::new("--").style(bright).options(right));
                            }
                        }
                    }
                }

                let mut chart = popup.child().layout(flex::row().gap(sz::XS));
                {
                    let mut axis = chart
                        .child()
                        .item(flex::item().height(100.0))
                        .layout(flex::column().align(Align::End).justify(Justify::SpaceBetween));
                    for value in [scale, scale / 2.0, 0.0] {
                        axis.child().insert(Text::new(format_args!("{value:.1} ms")).style(dim));
                    }
                }

                let mut graph = chart
                    .child()
                    .item(flex::item().width(300.0).height(100.0))
                    .layout(flex::row().align(Align::End))
                    .pad(sz::BORDER);
                graph.clip_rounded(sz::RADIUS_INNER);
                graph.insert(well());
                for &millis in &*bars {
                    graph
                        .child()
                        .item(flex::item().width(Sizing::grow()).height(98.0 * millis / scale))
                        .insert(Rectangle::new().background(colors::ACCENT));
                }
            }
        }
    }
}

/// cards move between columns by drag and drop
struct DragPage {
    columns: [(&'static str, Vec<u32>); 3],
}

impl Default for DragPage {
    fn default() -> Self {
        Self {
            columns: [
                ("todo", vec![1, 2, 3, 4]),
                ("doing", vec![5, 6]),
                ("done", vec![7, 8, 9]),
            ],
        }
    }
}

impl DragPage {
    fn build(&mut self, ui: Ui<'_>) {
        let mut body = ui.layout(flex::column()).pad(sz::LG);
        body.insert(panel());
        board(
            body.child().item(flex::item().grow()).ui(),
            &mut self.columns,
            56.0,
            sz::SM,
            |column, name| {
                column.insert(well());
                column
                    .child()
                    .insert(Text::new(name).style(TextStyle::new().size(sz::SM).color(colors::TEXT_MUTED)));
            },
            |mut ui: Ui<'_>, card, dragging| {
                let Some(card) = card else {
                    ui.insert(
                        Rectangle::new()
                            .border(Border::new(sz::BORDER, colors::CANVAS_BORDER))
                            .radius(sz::RADIUS_INNER),
                    );
                    return;
                };
                let accent = colors::ITEMS[card as usize % colors::ITEMS.len()];
                let mix = |a: Color, b: Color, t: f32| {
                    let ch = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
                    Color::rgb(ch(a.red, b.red), ch(a.green, b.green), ch(a.blue, b.blue))
                };
                let lift = if dragging { 1.0 } else { 0.0 };
                let base = mix(colors::SURFACE, accent, 0.18 + lift * 0.12);
                let fill = [
                    GradientStop::new(0.0, mix(base, Color::WHITE, 0.08 + lift * 0.06)),
                    GradientStop::new(0.22, base),
                    GradientStop::new(1.0, mix(base, colors::BACKGROUND, 0.28)),
                ];
                let border = if dragging {
                    Border::new(sz::BORDER, colors::ACCENT)
                } else {
                    Border::new(sz::BORDER, LinearGradient::new(&colors::RIM).angle(90.0))
                };
                let mut ui = ui
                    .layout(flex::row().gap(sz::SM).align(Align::Center))
                    .pad(Sides::xy(sz::SM, 0.0));
                ui.insert(
                    Rectangle::new()
                        .background(LinearGradient::new(&fill).angle(90.0))
                        .border(border)
                        .radius(sz::RADIUS_INNER),
                );
                ui.child()
                    .item(flex::item().width(sz::XXS).height(sz::MD))
                    .insert(Rectangle::new().background(accent).radius(1.0));
                ui.child().insert(
                    Text::new(format_args!("card {card}")).style(TextStyle::new().size(sz::MD).color(colors::TEXT)),
                );
            },
        );
    }
}

struct TextPage {
    input: TextInputState,
    area: TextInputState,
    text: String,
    spans: Vec<Span<'static>>,
    resize: ResizeState,
    wrap: TextWrap,
    overflow: TextOverflow,
    horizontal: HorizontalAlign,
    vertical: VerticalAlign,
    max_lines: Option<u16>,
    split: SplitState,
    scroll: ScrollState,
}

impl Default for TextPage {
    fn default() -> Self {
        let mut text = String::new();
        let mut spans = Vec::new();
        for (value, style) in [
            (
                "Type specimen / 02\n",
                SpanStyle::new()
                    .size(sz::XXL)
                    .weight(700)
                    .style(FontStyle::Italic)
                    .color(colors::ACCENT),
            ),
            ("😀 🚀 🌈 ❤️ 👨‍👩‍👧‍👦 🇺🇸 1️⃣\n", SpanStyle::new().size(sz::XXL)),
            ("Text ©  Emoji ©️\n\n", SpanStyle::new().color(colors::TEXT)),
            ("One paragraph can mix inherited body text with ", SpanStyle::new()),
            ("large type", SpanStyle::new().size(sz::XL).color(colors::TEXT)),
            (", ", SpanStyle::new()),
            ("bold", SpanStyle::new().weight(700).color(colors::TEXT)),
            (", ", SpanStyle::new()),
            ("italic", SpanStyle::new().style(FontStyle::Italic).color(colors::TEXT)),
            (", ", SpanStyle::new()),
            (
                "oblique",
                SpanStyle::new().style(FontStyle::Oblique).color(colors::TEXT),
            ),
            (", and ", SpanStyle::new()),
            ("small details", SpanStyle::new().size(sz::SM).color(colors::TEXT_MUTED)),
            (
                ". Every styled span participates in the same wrapping, alignment, measurement, clipping, and ellipsis behavior. Resize the panel to watch the whole paragraph reflow.",
                SpanStyle::new(),
            ),
        ] {
            let start = text.len();
            text.push_str(value);
            spans.push(Span::new(start..text.len()).style(style));
        }

        Self {
            input: TextInputState::default(),
            area: TextInputState::default(),
            text,
            spans,
            resize: ResizeState::new().size(Size::new(560.0, 360.0)),
            wrap: TextWrap::Word,
            overflow: TextOverflow::Clip,
            horizontal: HorizontalAlign::Left,
            vertical: VerticalAlign::Top,
            max_lines: None,
            split: SplitState::new().extent(sz::SIDEBAR),
            scroll: ScrollState::new(),
        }
    }
}

impl TextPage {
    fn build(&mut self, ui: Ui<'_>) {
        let mut panes = split(ui, &mut self.split);
        {
            let mut sidebar = panes.first().layout(flex::column().gap(sz::XS)).pad(sz::LG);
            sidebar.insert(panel());
            sidebar
                .child()
                .insert(Text::new("PARAMETERS").style(TextStyle::new().size(sz::MD).color(colors::ACCENT)));
            let mut controls = scroll_area(sidebar.child().item(flex::item().grow()).ui(), &mut self.scroll)
                .layout(flex::column().gap(sz::LG));
            choices(
                controls.child().ui(),
                "wrap",
                &mut self.wrap,
                &[
                    ("None", TextWrap::None),
                    ("Word", TextWrap::Word),
                    ("Character", TextWrap::Character),
                ],
            );
            choices(
                controls.child().ui(),
                "overflow",
                &mut self.overflow,
                &[("Clip", TextOverflow::Clip), ("Ellipsis", TextOverflow::Ellipsis)],
            );
            choices(
                controls.child().ui(),
                "horizontal",
                &mut self.horizontal,
                &[
                    ("Left", HorizontalAlign::Left),
                    ("Center", HorizontalAlign::Center),
                    ("Right", HorizontalAlign::Right),
                ],
            );
            choices(
                controls.child().ui(),
                "vertical",
                &mut self.vertical,
                &[
                    ("Top", VerticalAlign::Top),
                    ("Center", VerticalAlign::Center),
                    ("Bottom", VerticalAlign::Bottom),
                ],
            );
            choices(
                controls.child().ui(),
                "max lines",
                &mut self.max_lines,
                &[("All", None), ("3", Some(3)), ("6", Some(6))],
            );
        }
        let options = TextOptions {
            wrap: self.wrap,
            overflow: self.overflow,
            horizontal_align: self.horizontal,
            vertical_align: self.vertical,
            max_lines: self.max_lines,
        };
        let mut preview = panes
            .second()
            .layout(flex::column().gap(sz::SM).align(Align::Stretch))
            .pad(sz::LG);
        preview.insert(panel());
        preview
            .child()
            .insert(Text::new("TEXT").style(TextStyle::new().size(sz::MD).color(colors::ACCENT)));
        for (state, multiline, height, placeholder) in [
            (&mut self.input, false, 40.0, "Type here"),
            (&mut self.area, true, 120.0, "Type a few lines"),
        ] {
            let mut field = preview
                .child()
                .item(flex::item().width(Sizing::grow()).height(height))
                .ui();
            let focused = field.interact(interact::focus());
            let hovered = field.interact(interact::press()).hovered;
            let border = if focused {
                Border::new(sz::BORDER, colors::ACCENT_DARK)
            } else if hovered {
                Border::new(sz::BORDER, colors::CANVAS_BORDER)
            } else {
                Border::new(sz::BORDER, colors::BORDER)
            };
            field.insert(
                Rectangle::new()
                    .background(LinearGradient::new(&colors::INPUT).angle(90.0))
                    .border(border)
                    .radius(sz::RADIUS_INNER),
            );
            TextInput::new(state)
                .multiline(multiline)
                .style(TextStyle {
                    size: sz::MD,
                    color: colors::TEXT,
                    ..TextStyle::default()
                })
                .padding(Sides::xy(sz::SM, 10.0))
                .placeholder(placeholder)
                .placeholder_color(colors::TEXT_MUTED)
                .selection_background(colors::ACCENT_DARK)
                .cursor_background(colors::ACCENT)
                .build(field);
        }
        let mut viewport = preview
            .child()
            .item(flex::item().grow())
            .layout(flex::column())
            .pad(sz::SM);
        viewport.clip();
        viewport.insert(well());
        let mut paragraph = resize_box(viewport.child().ui(), &mut self.resize)
            .layout(())
            .pad(sz::LG);
        paragraph.clip();
        paragraph.insert(
            Rectangle::new()
                .background(colors::CANVAS)
                .border(Border::new(sz::BORDER, colors::CANVAS_BORDER))
                .radius(sz::RADIUS_INNER),
        );
        paragraph.child().insert(
            RichText::new(&self.text, &self.spans)
                .style(TextStyle {
                    size: sz::LG,
                    color: colors::TEXT_MUTED,
                    ..TextStyle::default()
                })
                .options(options),
        );
    }
}

struct LayoutPage {
    canvas: CanvasConfig,
    resize: ResizeState,
    scroll: ScrollState,
    split: SplitState,
}

impl Default for LayoutPage {
    fn default() -> Self {
        Self {
            canvas: CanvasConfig::default(),
            resize: ResizeState::new().size(Size::new(560.0, 360.0)),
            scroll: ScrollState::default(),
            split: SplitState::new().extent(sz::SIDEBAR),
        }
    }
}

impl LayoutPage {
    fn build(&mut self, ui: Ui<'_>) {
        let unit = Size::uniform(sz::SM);
        let mut panes = split(ui, &mut self.split);
        {
            let mut sidebar = panes.first().layout(flex::column().gap(sz::XS)).pad(sz::LG);
            sidebar.insert(panel());
            sidebar
                .child()
                .insert(Text::new("PARAMETERS").style(TextStyle::new().size(sz::MD).color(colors::ACCENT)));
            let mut controls = scroll_area(sidebar.child().item(flex::item().grow()).ui(), &mut self.scroll)
                .layout(flex::column().gap(sz::LG));
            choices(
                controls.child().ui(),
                "layout",
                &mut self.canvas.layout,
                &[
                    ("Flex", CanvasLayout::Flex),
                    ("Wrap", CanvasLayout::Wrap),
                    ("Grid", CanvasLayout::Grid),
                ],
            );
            if matches!(self.canvas.layout, CanvasLayout::Flex | CanvasLayout::Wrap) {
                choices(
                    controls.child().ui(),
                    "axis",
                    &mut self.canvas.axis,
                    &[("Horizontal", Axis::Horizontal), ("Vertical", Axis::Vertical)],
                );
                choices(
                    controls.child().ui(),
                    "justify",
                    &mut self.canvas.justify,
                    &[
                        ("Start", Justify::Start),
                        ("Center", Justify::Center),
                        ("End", Justify::End),
                        ("Between", Justify::SpaceBetween),
                        ("Around", Justify::SpaceAround),
                        ("Evenly", Justify::SpaceEvenly),
                    ],
                );
                choices(
                    controls.child().ui(),
                    "align",
                    &mut self.canvas.align,
                    &[
                        ("Start", Align::Start),
                        ("Center", Align::Center),
                        ("End", Align::End),
                        ("Stretch", Align::Stretch),
                    ],
                );
                choices(
                    controls.child().ui(),
                    "sizing",
                    &mut self.canvas.sizing,
                    &[
                        ("Fixed", ItemSizing::Fixed),
                        ("Fit", ItemSizing::Fit),
                        ("Grow", ItemSizing::Grow),
                    ],
                );
            }
            choices(
                controls.child().ui(),
                "zoom",
                &mut self.canvas.zoom,
                &[("75%", 0.75), ("100%", 1.0), ("125%", 1.25)],
            );
            choices(
                controls.child().ui(),
                "gap",
                &mut self.canvas.gap_steps,
                &[("0", 0), ("1", 1), ("2", 2), ("3", 3)],
            );
            choices(
                controls.child().ui(),
                "padding",
                &mut self.canvas.padding_steps,
                &[("0", 0), ("1", 1), ("2", 2), ("3", 3)],
            );
            choices(
                controls.child().ui(),
                "transition",
                &mut self.canvas.transition,
                &[
                    ("Off", Transition::Off),
                    ("Spring", Transition::Spring),
                    ("Tween", Transition::Tween),
                ],
            );
        }
        let mut preview = panes.second().layout(flex::column().gap(sz::SM)).pad(sz::LG);
        preview.insert(panel());
        preview
            .child()
            .insert(Text::new("LIVE VIEW").style(TextStyle::new().size(sz::MD).color(colors::ACCENT)));
        let mut viewport = preview
            .child()
            .item(flex::item().grow())
            .layout(flex::column())
            .pad(sz::SM);
        viewport.clip();
        viewport.insert(well());
        canvas_view(resize_box(viewport.child().ui(), &mut self.resize), self.canvas, unit);
    }
}

struct ScrollPage {
    demo: ScrollDemo<f32>,
    split: SplitState,
    scroll: ScrollState,
}

impl Default for ScrollPage {
    fn default() -> Self {
        Self {
            demo: ScrollDemo::default(),
            split: SplitState::new().extent(sz::SIDEBAR),
            scroll: ScrollState::new(),
        }
    }
}

impl ScrollPage {
    fn build(&mut self, ui: Ui<'_>) {
        let mut panes = split(ui, &mut self.split);
        {
            let previous = (self.demo.axis, self.demo.count);
            let (current, offset) = self.demo.list.position();
            let (far_target, far_label) = self.demo.far_target();
            let mut sidebar = panes.first().layout(flex::column().gap(sz::XS)).pad(sz::LG);
            sidebar.insert(panel());
            sidebar
                .child()
                .insert(Text::new("SCROLL").style(TextStyle::new().size(sz::MD).color(colors::ACCENT)));
            let mut controls = scroll_area(sidebar.child().item(flex::item().grow()).ui(), &mut self.scroll)
                .layout(flex::column().gap(sz::LG));
            choices(
                controls.child().ui(),
                "axis",
                &mut self.demo.axis,
                &[("Vertical", Axis::Vertical), ("Horizontal", Axis::Horizontal)],
            );
            choices(
                controls.child().ui(),
                "count",
                &mut self.demo.count,
                &[
                    ("100", Some(100)),
                    ("1k", Some(1_000)),
                    ("100k", Some(100_000)),
                    ("Infinite", None),
                ],
            );
            choices(
                controls.child().ui(),
                "animation",
                &mut self.demo.transition,
                &[
                    ("Off", Transition::Off),
                    ("Spring", Transition::Spring),
                    ("Tween", Transition::Tween),
                ],
            );
            if (self.demo.axis, self.demo.count) != previous {
                self.demo.list = ScrollListState::default();
            }
            {
                let mut group = controls.child().layout(flex::column().gap(sz::XXS));
                group
                    .child()
                    .insert(Text::new("navigate").style(TextStyle::new().size(sz::MD).color(colors::TEXT_MUTED)));
                let mut actions = group
                    .child()
                    .layout(wrap::horizontal().item_gap(sz::XXS).run_gap(sz::XXS));
                if button(actions.child().ui(), "Top", false) {
                    self.demo.list.scroll_to(0, 0.0);
                }
                if button(actions.child().ui(), "-5", false) {
                    self.demo.list.scroll_to(current.saturating_sub(5), 0.0);
                }
                if button(actions.child().ui(), "+5", false) {
                    self.demo.list.scroll_to(current + 5, 0.0);
                }
                if button(actions.child().ui(), far_label, false) {
                    self.demo.list.scroll_to(far_target, 0.0);
                }
                if button(actions.child().ui(), "Jump 0", false) {
                    self.demo.list.jump_to(0, 0.0);
                }
            }
            controls.child().insert(
                Text::new(format_args!("row {current}  ·  {offset:.0} px"))
                    .style(TextStyle::new().size(sz::SM).color(colors::TEXT_DIM)),
            );
        }
        let mut preview = panes.second().layout(flex::column().gap(sz::SM)).pad(sz::LG);
        preview.insert(panel());
        preview
            .child()
            .insert(Text::new("LIST").style(TextStyle::new().size(sz::MD).color(colors::ACCENT)));
        let mut frame = preview
            .child()
            .item(flex::item().grow())
            .layout(flex::column())
            .pad(sz::BORDER);
        frame.clip_rounded(sz::RADIUS_INNER);
        frame.insert(well());
        let horizontal = self.demo.axis == Axis::Horizontal;
        let animation = self.demo.animation();
        let mut inner = frame.child().item(flex::item().grow()).layout(());
        inner.clip_rounded(sz::RADIUS_INNER - sz::BORDER);
        let mut rows = ScrollList::new(&mut self.demo.list)
            .axis(self.demo.axis)
            .count(self.demo.count)
            .animation(animation)
            .scroll_speed(2.0)
            .inertia_friction(3.0)
            .minimum_thumb_extent(sz::XXL)
            .floating(true)
            .begin(inner.child().ui());
        while let Some((index, ui)) = rows.next() {
            let accent = colors::ITEMS[index % colors::ITEMS.len()];
            if horizontal {
                let mut cell = ui.layout(flex::column()).pad(Sides::xy(sz::XXS, sz::SM));
                cell.constrain(Constraints::new().width(sz::SCROLL_ITEM_WIDTH));
                let mut card = cell
                    .child()
                    .item(flex::item().grow())
                    .layout(flex::column().gap(sz::XS).align(Align::Center).justify(Justify::Center))
                    .pad(sz::SM);
                card.insert(panel());
                card.child()
                    .item(flex::item().width(sz::XL).height(sz::XXS))
                    .insert(Rectangle::new().background(accent).radius(2.0));
                card.child().insert(
                    Text::new(format_args!("{index}")).style(TextStyle::new().size(sz::LG).color(colors::TEXT)),
                );
                card.child().insert(
                    Text::new(format_args!("item {}", ITEMS[index % ITEMS.len()].label))
                        .style(TextStyle::new().size(sz::SM).color(colors::TEXT_DIM)),
                );
            } else {
                let background = if index.is_multiple_of(2) {
                    colors::BACKGROUND
                } else {
                    colors::SURFACE
                };
                let extra = (index % 4) as f32 * sz::XXS;
                let mut row = ui
                    .layout(flex::row().gap(sz::SM).align(Align::Center))
                    .pad(Sides::xy(sz::MD, sz::SM + extra));
                row.insert(Rectangle::new().background(background));
                row.child()
                    .item(flex::item().width(sz::XXS).height(sz::MD))
                    .insert(Rectangle::new().background(accent).radius(1.0));
                row.child().item(flex::item().width(sz::XXXXL)).insert(
                    Text::new(format_args!("{index}")).style(TextStyle::new().size(sz::SM).color(colors::TEXT_DIM)),
                );
                row.child().insert(
                    Text::new(format_args!("Row {}", ITEMS[index % ITEMS.len()].label))
                        .style(TextStyle::new().size(sz::MD).color(colors::TEXT)),
                );
            }
        }
        if let Some(bar) = rows.scrollbar() {
            scrollbar(bar);
        }
    }
}

fn split<'a>(ui: Ui<'a>, state: &mut SplitState) -> SplitParts<'a, DesktopContext> {
    let mut view = Split::new(state).divider_extent(sz::LG).begin(ui);
    {
        let divider = view.divider();
        let active = divider.hovered || divider.active;
        let marker = match divider.axis {
            Axis::Horizontal => Size::new(sz::BORDER_STRONG, sz::XXXL),
            Axis::Vertical => Size::new(sz::XXXL, sz::BORDER_STRONG),
        };
        let mut row = divider
            .ui
            .layout(flex::row().align(Align::Center).justify(Justify::Center));
        row.child()
            .item(flex::item().width(marker.width).height(marker.height))
            .insert(
                Rectangle::new()
                    .background(if active { colors::ACCENT } else { colors::BORDER })
                    .radius(sz::BORDER),
            );
    }
    view
}

fn resize_box<'a>(ui: Ui<'a>, state: &mut ResizeState) -> Ui<'a> {
    let mut view = Resize::new(state).grip_size(Size::uniform(sz::MD)).begin(ui);
    while let Some(grip) = view.next_grip() {
        let marker = match grip.edge {
            ResizeEdge::Right => Size::new(sz::XXS, sz::XXXXL),
            ResizeEdge::Bottom => Size::new(sz::XXXXL, sz::XXS),
            ResizeEdge::Corner => Size::uniform(sz::XS),
        };
        let active = grip.hovered || grip.active;
        let color = if active {
            colors::ACCENT
        } else if grip.edge == ResizeEdge::Corner {
            colors::GRIP_CORNER
        } else {
            colors::GRIP
        };
        let mut row = grip
            .ui
            .layout(flex::row().align(Align::Center).justify(Justify::Center));
        row.child()
            .item(flex::item().width(marker.width).height(marker.height))
            .insert(
                Rectangle::new()
                    .background(color)
                    .radius(marker.width.min(marker.height) / 2.0),
            );
    }
    view.content()
}

fn button(mut ui: Ui<'_>, label: &str, selected: bool) -> bool {
    let press = ui.interact(interact::press());
    draw_button(ui, label, selected, press);
    press.clicked
}

fn draw_button<'a>(ui: Ui<'_>, label: impl Into<StrSource<'a>>, selected: bool, press: interact::press::Response) {
    let stops = if selected {
        &colors::BUTTON_SELECTED
    } else if press.hovered {
        &colors::BUTTON_HOVER
    } else {
        &colors::BUTTON
    };
    let border = if selected {
        Border::new(sz::BORDER, LinearGradient::new(&colors::RIM_SELECTED).angle(90.0))
    } else {
        Border::new(sz::BORDER, LinearGradient::new(&colors::RIM).angle(90.0))
    };
    let mut button = ui
        .layout(flex::row().align(Align::Center).justify(Justify::Center))
        .pad(Sides::xy(sz::SM, sz::XS));
    button.insert(
        Rectangle::new()
            .background(LinearGradient::new(stops).angle(if press.active { 270.0 } else { 90.0 }))
            .border(border)
            .radius(sz::RADIUS_CONTROL),
    );
    button
        .child()
        .insert(
            Text::new(label).style(TextStyle::new().size(sz::MD).color(if selected {
                colors::BACKGROUND
            } else {
                colors::TEXT
            })),
        );
}

fn choices<T: Copy + PartialEq>(ui: Ui<'_>, label: &str, selected: &mut T, options: &[(&str, T)]) {
    let mut group = ui.layout(flex::column().gap(sz::XXS));
    group
        .child()
        .insert(Text::new(label).style(TextStyle::new().size(sz::MD).color(colors::TEXT_MUTED)));
    select(
        group.child().ui(),
        selected,
        options,
        wrap::horizontal().item_gap(sz::XXS).run_gap(sz::XXS),
        draw_button,
    );
}

fn canvas_view(mut ui: Ui<'_>, config: CanvasConfig, unit: Size<f32>) {
    let background = Rectangle::new()
        .background(colors::CANVAS)
        .border(Border::new(sz::BORDER_STRONG, colors::CANVAS_BORDER))
        .radius(sz::RADIUS_INNER);
    // items keep one key across layouts so they animate between them
    let items = ui.scope();
    let padding = config.padding(unit);
    ui.clip();
    ui.insert(background);
    match config.layout {
        CanvasLayout::Flex => {
            let mut canvas = ui
                .layout(
                    flex::new(config.axis)
                        .gap(config.gap(config.axis, unit))
                        .align(config.align)
                        .justify(config.justify),
                )
                .pad(padding);
            for (index, spec) in ITEMS.into_iter().enumerate() {
                let (width, height) = config.item_sizing(index, unit);
                canvas_item(
                    canvas
                        .child()
                        .key(items, index)
                        .item(flex::item().width(width).height(height))
                        .ui(),
                    index,
                    spec,
                    config,
                );
            }
        }
        CanvasLayout::Wrap => {
            let cross = match config.axis {
                Axis::Horizontal => Axis::Vertical,
                Axis::Vertical => Axis::Horizontal,
            };
            let mut canvas = ui
                .layout(
                    wrap::new(config.axis)
                        .item_gap(config.gap(config.axis, unit))
                        .run_gap(config.gap(cross, unit))
                        .align(config.align)
                        .justify(config.justify),
                )
                .pad(padding);
            for (index, spec) in ITEMS.into_iter().enumerate() {
                let (width, height) = config.item_sizing(index, unit);
                canvas_item(
                    canvas
                        .child()
                        .key(items, index)
                        .item(wrap::item().width(width).height(height))
                        .ui(),
                    index,
                    spec,
                    config,
                );
            }
        }
        CanvasLayout::Grid => {
            let grid = grid::new(5)
                .column_gap(config.gap(Axis::Horizontal, unit))
                .row_gap(config.gap(Axis::Vertical, unit));
            let mut canvas = ui.layout(grid).pad(padding);
            for (index, spec) in ITEMS.into_iter().enumerate() {
                canvas_item(
                    canvas
                        .child()
                        .key(items, index)
                        .item(
                            grid::item()
                                .row_span(spec.rows)
                                .column_span(spec.columns)
                                .height(5.0 * unit.height * config.zoom),
                        )
                        .ui(),
                    index,
                    spec,
                    config,
                );
            }
        }
    }
}

fn canvas_item(ui: Ui<'_>, index: usize, spec: blit_demo::ItemSpec, config: CanvasConfig) {
    let color = colors::ITEMS[index];
    let stops = [
        GradientStop::new(
            0.0,
            Color::rgb(
                color.red.saturating_add(56),
                color.green.saturating_add(56),
                color.blue.saturating_add(56),
            ),
        ),
        GradientStop::new(
            1.0,
            Color::rgb(
                color.red.saturating_sub(64),
                color.green.saturating_sub(64),
                color.blue.saturating_sub(64),
            ),
        ),
    ];
    let mut item = ui.layout(flex::column().align(Align::Center).justify(Justify::Center));
    if let Some(motion) = config.transition.motion() {
        item.motion(motion);
    }
    item.insert(
        Rectangle::new()
            .background(LinearGradient::new(&stops).angle(45.0))
            .radius(sz::XXS),
    );
    item.child()
        .insert(Text::new(spec.label).style(TextStyle::new().size(sz::MD * config.zoom).color(Color::WHITE)));
    if let Some(anchor) = spec.badge {
        let canvas = item.parent_id();
        let item_id = item.id();
        let mut badge = item
            .child()
            .place(
                item_id,
                absolute::place()
                    .target_anchor(anchor)
                    .child_anchor(Anchor::Center)
                    .width(sz::BADGE_WIDTH * config.zoom)
                    .height(sz::LG * config.zoom),
            )
            .layout(flex::row().align(Align::Center).justify(Justify::Center));
        badge.parent(canvas).z_index(1);
        badge.insert(
            Rectangle::new()
                .background(colors::BACKGROUND)
                .border(Border::new(sz::BORDER, Color::WHITE))
                .radius(sz::XXS),
        );
        badge.child().insert(
            Text::new("ABS").style(
                TextStyle::new()
                    .size((sz::XS * config.zoom).max(sz::XS))
                    .color(Color::WHITE),
            ),
        );
    }
}

fn scroll_area<'a>(ui: Ui<'a>, state: &mut ScrollState) -> Ui<'a> {
    let mut view = Scroll::new(state)
        .scroll_speed(2.0)
        .inertia_friction(3.0)
        .minimum_thumb_extent(sz::XXL)
        .floating(true)
        .begin(ui);
    if let Some(bar) = view.scrollbar() {
        scrollbar(bar);
    }
    view.content()
}

fn scrollbar(mut bar: ScrollBar<'_, DesktopContext>) {
    bar.track.fit(Fit::exact(Size::uniform(10.0)));
    let color = if bar.active { colors::TEXT_DIM } else { colors::BORDER };
    let mut thumb = bar.thumb().layout(()).pad(2.0);
    thumb.child().insert(Rectangle::new().background(color).radius(3.0));
}

fn panel() -> Rectangle<'static> {
    Rectangle::new()
        .background(LinearGradient::new(&colors::SURFACE_RAISED).angle(90.0))
        .border(Border::new(sz::BORDER, LinearGradient::new(&colors::RIM).angle(90.0)))
        .radius(sz::RADIUS_PANEL)
}

fn well() -> Rectangle<'static> {
    Rectangle::new()
        .background(LinearGradient::new(&colors::WELL_RECESSED).angle(90.0))
        .border(Border::new(sz::BORDER, LinearGradient::new(&colors::RIM_INSET).angle(90.0)))
        .radius(sz::RADIUS_INNER)
}

mod sz {

    pub const BORDER: f32 = 1.0;
    pub const BORDER_STRONG: f32 = 2.0;

    pub const RADIUS_CONTROL: f32 = 4.0;
    pub const RADIUS_INNER: f32 = 6.0;
    pub const RADIUS_PANEL: f32 = 8.0;

    pub const XXS: f32 = 4.0;
    pub const XS: f32 = 8.0;
    pub const SM: f32 = 12.0;
    pub const MD: f32 = 14.0;
    pub const LG: f32 = 18.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 32.0;
    pub const XXXL: f32 = 48.0;
    pub const XXXXL: f32 = 64.0;

    pub const SIDEBAR: f32 = 360.0;
    pub const SCROLL_ITEM_WIDTH: f32 = 110.0;
    pub const BADGE_WIDTH: f32 = 36.0;
}

mod graphics;

mod colors {
    use blit_gui::{color::Color, style::GradientStop};

    pub const BACKGROUND: Color = Color::rgb(16, 19, 22);
    pub const SURFACE: Color = Color::rgb(24, 28, 32);
    pub const TRACK: Color = Color::rgb(19, 22, 25);
    pub const CANVAS: Color = Color::rgb(30, 35, 39);
    pub const CANVAS_BORDER: Color = Color::rgb(86, 94, 99);
    pub const GRIP: Color = Color::rgb(88, 97, 104);
    pub const GRIP_CORNER: Color = Color::rgb(157, 164, 163);
    pub const BORDER: Color = Color::rgb(62, 70, 76);
    pub const TEXT: Color = Color::rgb(222, 222, 210);
    pub const TEXT_MUTED: Color = Color::rgb(156, 165, 167);
    pub const TEXT_DIM: Color = Color::rgb(116, 128, 135);
    pub const ACCENT: Color = Color::rgb(226, 184, 107);
    pub const ACCENT_DARK: Color = Color::rgb(112, 88, 49);
    pub const SURFACE_RAISED: [GradientStop; 3] = [
        GradientStop::new(0.0, Color::rgb(31, 36, 41)),
        GradientStop::new(0.18, Color::rgb(26, 30, 35)),
        GradientStop::new(1.0, Color::rgb(22, 26, 30)),
    ];
    pub const WELL_RECESSED: [GradientStop; 2] = [
        GradientStop::new(0.0, Color::rgb(17, 20, 23)),
        GradientStop::new(1.0, Color::rgb(21, 25, 29)),
    ];
    pub const BUTTON: [GradientStop; 3] = [
        GradientStop::new(0.0, Color::rgb(48, 56, 62)),
        GradientStop::new(0.5, Color::rgb(33, 39, 44)),
        GradientStop::new(1.0, Color::rgb(22, 26, 30)),
    ];
    pub const INPUT: [GradientStop; 2] = [
        GradientStop::new(0.0, Color::rgb(48, 54, 59)),
        GradientStop::new(1.0, Color::rgb(40, 46, 51)),
    ];
    pub const BUTTON_HOVER: [GradientStop; 3] = [
        GradientStop::new(0.0, Color::rgb(62, 72, 80)),
        GradientStop::new(0.5, Color::rgb(44, 52, 58)),
        GradientStop::new(1.0, Color::rgb(31, 36, 42)),
    ];
    pub const BUTTON_SELECTED: [GradientStop; 3] = [
        GradientStop::new(0.0, Color::rgb(246, 212, 148)),
        GradientStop::new(0.5, Color::rgb(224, 180, 104)),
        GradientStop::new(1.0, Color::rgb(176, 132, 64)),
    ];
    pub const RIM: [GradientStop; 3] = [
        GradientStop::new(0.0, Color::rgb(96, 108, 116)),
        GradientStop::new(0.16, Color::rgb(58, 66, 72)),
        GradientStop::new(1.0, Color::rgb(34, 40, 45)),
    ];
    pub const RIM_SELECTED: [GradientStop; 3] = [
        GradientStop::new(0.0, Color::rgb(252, 232, 186)),
        GradientStop::new(0.2, Color::rgb(226, 184, 107)),
        GradientStop::new(1.0, Color::rgb(154, 116, 56)),
    ];
    pub const RIM_INSET: [GradientStop; 3] = [
        GradientStop::new(0.0, Color::rgb(12, 14, 17)),
        GradientStop::new(0.84, Color::rgb(38, 44, 50)),
        GradientStop::new(1.0, Color::rgb(66, 75, 82)),
    ];
    pub const ITEMS: [Color; 10] = [
        Color::rgb(181, 145, 86),
        Color::rgb(117, 145, 136),
        Color::rgb(180, 107, 77),
        Color::rgb(144, 148, 146),
        Color::rgb(166, 151, 115),
        Color::rgb(109, 132, 147),
        Color::rgb(144, 150, 105),
        Color::rgb(160, 119, 99),
        Color::rgb(133, 130, 145),
        Color::rgb(159, 128, 122),
    ];
}
