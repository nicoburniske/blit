use std::io;

use blit::{
    Axis, Constraints, Easing, KeyboardEvent, Scalar, Scope, Sides, Size, Tween, Widget,
    input::{Input, Key},
};
use blit_demo::{CanvasConfig, CanvasLayout, ITEMS, ItemSizing, ScrollDemo, Transition, board, select};
use blit_tui::{
    TuiContext, Ui,
    color::Color,
    interact,
    layout::{Align, Justify, Sizing, absolute, absolute::Anchor, flex, grid, wrap},
    text::{
        HorizontalAlign, RichText, Span, SpanStyle, Text, TextAttributes, TextOptions, TextOverflow, TextWrap,
        VerticalAlign,
    },
    widgets::{
        bar_chart::BarChart,
        block::{Block, Border, BorderStyle, Title},
        gauge::Gauge,
        popover::{Popover, PopoverClose, PopoverState},
        resize::{Resize, ResizeEdge, ResizeGrip, ResizeState},
        scroll::{Scroll, ScrollList, ScrollListState, ScrollState},
        sparkline::Sparkline,
        split::{Split, SplitDivider, SplitState},
        text_input::{TextInput, TextInputState},
        tint::Tint,
    },
};

// the canvas is named in the root scope beside the modal backdrop

fn main() -> io::Result<()> {
    let mut demo = Demo::default();
    blit_tui::run(|ui| demo.show(ui))
}

struct Demo {
    page: Page,
    layout: LayoutPage,
    text: TextPage,
    widgets: WidgetsPage,
    scroll: ScrollPage,
    drag: DragPage,
    settings: PopoverState,
    modal: Modal,
    performance: PopoverState,
    show_performance: bool,
}

impl Default for Demo {
    fn default() -> Self {
        Self {
            page: Page::default(),
            layout: LayoutPage::default(),
            text: TextPage::default(),
            widgets: WidgetsPage::default(),
            scroll: ScrollPage::default(),
            drag: DragPage::default(),
            settings: PopoverState::new(),
            modal: Modal::default(),
            performance: PopoverState::new(),
            show_performance: true,
        }
    }
}

impl Demo {
    fn show(&mut self, mut ui: Ui<'_>) {
        let quit = ui.interact(interact::keyboard(|input| match input {
            KeyboardEvent::Text("q") => Some(()),
            _ => None,
        }));
        if !self.modal.open && quit.is_some() {
            ui.context_mut().quit = true;
            return;
        }
        let mut root = ui.layout(flex::column().gap(1).align(Align::Stretch)).pad(1);
        root.insert(Block::new().background(colors::BACKGROUND));
        {
            let mut header = root
                .child()
                .item(flex::item().height(1))
                .layout(flex::row().align(Align::Center).gap(1));
            header.insert(Block::new().background(colors::SURFACE));
            header.child().build(|ui: Ui<'_>| {
                let mut logo = ui.layout(flex::row().align(Align::Center));
                logo.insert(Block::new().background(colors::ACCENT));
                logo.child().insert(
                    Text::new(" blit ")
                        .color(colors::SURFACE)
                        .attributes(TextAttributes::BOLD),
                );
            });
            header.child().build(select(
                &mut self.page,
                &[
                    (" layout ", Page::Layout),
                    (" text ", Page::Text),
                    (" widgets ", Page::Widgets),
                    (" scroll ", Page::Scroll),
                    (" drag & drop ", Page::Drag),
                ],
                flex::row().gap(1),
                draw_button,
            ));
            if header.child().build(&mut self.modal) {
                self.settings.open = false;
            }
            header.child().item(flex::item().grow()).insert(());
            Popover::new(&mut self.settings)
                .target_anchor(Anchor::BottomRight)
                .child_anchor(Anchor::TopRight)
                .open_on_hover(true)
                .close(PopoverClose::Exit)
                .begin(header.child())
                .trigger(|ui, press, open| draw_button(ui, " settings ", open, press))
                .content(|ui| {
                    let mut popup = ui.layout(flex::column().gap(1)).pad(1);
                    popup.insert(
                        Block::new()
                            .background(colors::SURFACE)
                            .border(Border::new(colors::ACCENT).style(BorderStyle::Rounded)),
                    );
                    if popup
                        .child()
                        .build(Button::new(" show performance ", self.show_performance))
                    {
                        self.show_performance = !self.show_performance;
                    }
                    if popup.child().build(Button::new(" reset ", false)) {
                        *self = Self::default();
                    }
                    if popup.child().build(Button::new(" quit ", false)) {
                        popup.context_mut().quit = true;
                    }
                });
        }
        match self.page {
            Page::Layout => root.child().item(flex::item().grow()).build(&mut self.layout),
            Page::Text => root.child().item(flex::item().grow()).build(&mut self.text),
            Page::Widgets => root.child().item(flex::item().grow()).build(&mut self.widgets),
            Page::Scroll => root.child().item(flex::item().grow()).build(&mut self.scroll),
            Page::Drag => root.child().item(flex::item().grow()).build(&mut self.drag),
        };
        root.context_mut().profiler.set_enabled(self.show_performance);
        if self.show_performance {
            let border = Border::new(colors::ACCENT).style(BorderStyle::Rounded);
            let mut overlay = root
                .place(
                    blit::Id::ROOT,
                    absolute::place()
                        .target_anchor(Anchor::BottomRight)
                        .child_anchor(Anchor::BottomRight)
                        .x(-1)
                        .y(-1),
                )
                .layout(());
            Popover::new(&mut self.performance)
                .target_anchor(Anchor::TopRight)
                .child_anchor(Anchor::BottomRight)
                .close(PopoverClose::Manual)
                .begin(overlay.child())
                .trigger(|ui, press, open| {
                    let fps = ui.context().profiler.fps();
                    let latest = ui.context().profiler.total().latest;
                    let mut badge = ui.layout(flex::row().gap(1).align(Align::Center)).pad(1);
                    badge.insert(
                        Block::new()
                            .background(if press.hovered || open {
                                colors::TRACK
                            } else {
                                colors::SURFACE_HIGH
                            })
                            .border(border),
                    );
                    badge
                        .child()
                        .item(flex::item().width(1).height(1))
                        .insert(Block::new().background(colors::ACCENT));
                    let scratch = badge.scratch();
                    let fps = fps.map(|fps| scratch.fmt(format_args!("{fps:03.0}")));
                    let total = latest.map(|total| scratch.fmt(format_args!("{:6.2}", total.as_secs_f64() * 1000.0)));
                    badge.child().insert(
                        Text::new(format_args!(
                            "FPS {} | {} ms",
                            fps.as_deref().unwrap_or("---"),
                            total.as_deref().unwrap_or("    --"),
                        ))
                        .color(colors::TEXT)
                        .attributes(TextAttributes::BOLD),
                    );
                })
                .content(|ui| {
                    let right = TextOptions::new().horizontal_align(HorizontalAlign::Right);

                    let mut bars = ui.scratch().alloc(40);
                    bars.extend(
                        ui.context()
                            .profiler
                            .graph(None, 40)
                            .map(|duration| duration.as_secs_f32() * 1000.0),
                    );
                    let scale = bars.iter().copied().fold(0.001_f32, f32::max);

                    let mut panel = ui.layout(flex::column()).pad(1);
                    panel.insert(Block::new().background(colors::SURFACE_HIGH).border(border));

                    {
                        let mut table = panel.child().layout(grid::new(3).column_gap(2));
                        table.child().insert(Text::new("stage").color(colors::TEXT));
                        table
                            .child()
                            .insert(Text::new("average (ms)").color(colors::TEXT).options(right));
                        table
                            .child()
                            .insert(Text::new("p99 (ms)").color(colors::TEXT).options(right));
                        for index in 0..=table.context().profiler.stages().len() {
                            let (name, stats) = match index {
                                0 => ("total", table.context().profiler.total()),
                                i => {
                                    let stage = table.context().profiler.stages()[i - 1];
                                    (stage.name, stage.stats)
                                }
                            };
                            table.child().insert(Text::new(name).color(colors::TEXT));
                            for value in [stats.average, stats.p99] {
                                let text =
                                    value.map(|d| table.scratch().fmt(format_args!("{:.3}", d.as_secs_f64() * 1000.0)));
                                table.child().insert(
                                    Text::new(text.as_deref().unwrap_or("--"))
                                        .color(colors::TEXT)
                                        .options(right),
                                );
                            }
                        }
                    }

                    let mut chart = panel.child().layout(flex::row().gap(1));
                    {
                        let mut axis = chart
                            .child()
                            .item(flex::item().height(6))
                            .layout(flex::column().align(Align::End).justify(Justify::SpaceBetween));
                        for value in [scale, scale / 2.0, 0.0] {
                            axis.child()
                                .insert(Text::new(format_args!("{value:.3} ms")).color(colors::TEXT));
                        }
                    }

                    let mut graph = chart
                        .child()
                        .item(flex::item().width(40).height(6))
                        .layout(flex::row().align(Align::End));
                    graph.insert(Block::new().background(colors::TRACK));
                    for &millis in &*bars {
                        let eighths = (48.0 * millis / scale).round().clamp(0.0, 48.0) as usize;
                        let full = eighths / 8;
                        let partial = eighths % 8;
                        let mut bar = graph
                            .child()
                            .item(flex::item().width(1).height(full as i32 + i32::from(partial != 0)))
                            .layout(flex::column());
                        if partial != 0 {
                            bar.child().item(flex::item().width(1).height(1)).insert(
                                Text::new(["", "▁", "▂", "▃", "▄", "▅", "▆", "▇"][partial]).color(colors::ACCENT),
                            );
                        }
                        if full != 0 {
                            bar.child()
                                .item(flex::item().width(1).height(full as i32))
                                .insert(Block::new().background(colors::ACCENT));
                        }
                    }
                });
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

impl Widget<TuiContext> for &mut DragPage {
    type Response = ();

    fn build(self, ui: Ui<'_>) {
        ui.build(board(
            &mut self.columns,
            3,
            1,
            |column, name| column.insert(panel(colors::CANVAS, name)),
            |mut ui: Ui<'_>, card, dragging| {
                let Some(card) = card else {
                    ui.insert(Block::new().border(Border::new(colors::CANVAS_BORDER).style(BorderStyle::Rounded)));
                    return;
                };
                let border = if dragging { colors::TEXT } else { colors::BORDER };
                let mut ui = ui.layout(flex::row().align(Align::Center)).pad(Sides::xy(2, 0));
                ui.insert(
                    Block::new()
                        .background(colors::ITEMS[card as usize % colors::ITEMS.len()])
                        .border(Border::new(border).style(BorderStyle::Rounded)),
                );
                ui.child().insert(
                    Text::new(format_args!("card {card}"))
                        .color(colors::TEXT)
                        .attributes(TextAttributes::BOLD),
                );
            },
        ));
    }
}

struct Modal {
    open: bool,
    palette: PopoverState,
    accent: usize,
    dim: bool,
}

impl Default for Modal {
    fn default() -> Self {
        Self {
            open: false,
            palette: PopoverState::new(),
            accent: 0,
            dim: true,
        }
    }
}

impl Widget<TuiContext> for &mut Modal {
    type Response = bool;

    fn build(self, ui: Ui<'_>) -> bool {
        if let Input::Key(key) = ui.input()
            && key.key == Key::Escape
            && key.pressed
            && !key.repeat
        {
            if self.palette.open {
                self.palette.open = false;
            } else {
                self.open = false;
            }
        }
        let mut root = ui.layout(flex::column());
        let opened = root.child().build(Button::new(" modal ", self.open));
        if opened {
            self.open = true;
            self.palette.open = false;
        }
        let backdrop_key = 0;
        let backdrop = root.resolve(Scope::ROOT, backdrop_key);
        if self.open && root.node(backdrop).interact(interact::press()).clicked {
            self.open = false;
        }
        if !self.open {
            return opened;
        }
        let palettes = [
            (" ocean ", Color::Rgb(100, 210, 255)),
            (" ember ", Color::Rgb(255, 165, 100)),
            (" orchid ", Color::Rgb(205, 155, 255)),
        ];
        let (_, accent) = palettes[self.accent];
        let mut modal = root
            .place_in(
                Scope::ROOT,
                backdrop_key,
                blit::Id::ROOT,
                absolute::place()
                    .width(absolute::Sizing::full())
                    .height(absolute::Sizing::full()),
            )
            .parent(blit::Id::ROOT)
            .z_index(1);
        modal.insert(Tint::new([0, 0, 0], if self.dim { 180 } else { 80 }));
        let modal_id = modal.id();
        let mut panel = modal
            .place(
                modal_id,
                absolute::place()
                    .target_anchor(Anchor::Center)
                    .child_anchor(Anchor::Center),
            )
            .layout(flex::column().gap(1))
            .pad(1);
        panel.interact(interact::press());
        panel.insert(
            Block::new()
                .background(colors::SURFACE)
                .border(Border::new(accent).style(BorderStyle::Rounded)),
        );
        panel
            .child()
            .insert(Text::new("Appearance").color(accent).attributes(TextAttributes::BOLD));
        panel.child().build(|ui: Ui<'_>| {
            let mut preview = ui.layout(flex::column()).pad(1);
            preview.insert(
                Block::new()
                    .background(Color::Rgb(24, 28, 38))
                    .border(Border::new(accent).style(BorderStyle::Rounded)),
            );
            preview
                .child()
                .insert(Text::new("██  Preview").color(accent).attributes(TextAttributes::BOLD));
        });
        Popover::new(&mut self.palette)
            .parent(backdrop)
            .begin(panel.child())
            .trigger(|ui, press, open| draw_button(ui, " Accent color ▾ ", open, press))
            .content(|ui| {
                let mut menu = ui.layout(flex::column()).pad(1);
                menu.insert(
                    Block::new()
                        .background(colors::SURFACE)
                        .border(Border::new(accent).style(BorderStyle::Rounded)),
                );
                for (index, (name, _)) in palettes.into_iter().enumerate() {
                    if menu.child().build(Button::new(name, self.accent == index)) {
                        self.accent = index;
                        self.palette.open = false;
                    }
                }
            });
        let mut actions = panel.child().layout(flex::row().gap(2));
        if actions.child().build(Button::new(" Dim background ", self.dim)) {
            self.dim = !self.dim;
        }
        if actions.child().build(Button::new(" Done ", false)) {
            self.open = false;
        }

        opened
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
            resize: ResizeState::new().size(Size::new(64, 16)),
            scroll: ScrollState::default(),
            split: SplitState::new().extent(40),
        }
    }
}

impl Widget<TuiContext> for &mut LayoutPage {
    type Response = ();

    fn build(self, ui: Ui<'_>) {
        let LayoutPage {
            canvas,
            resize,
            scroll: layout_scroll,
            split: split_state,
        } = self;
        let mut body = ui.layout(flex::row());
        Split::new(split_state)
            .begin(body.child().item(flex::item().grow()))
            .first(|ui| {
                let mut sidebar = ui.layout(flex::column()).pad(1);
                sidebar.insert(panel(colors::SURFACE, " config "));
                Scroll::new(layout_scroll)
                    .minimum_thumb_extent(4)
                    .begin(sidebar.child().item(flex::item().grow()))
                    .content(|ui| {
                        let mut controls = ui.layout(flex::column().gap(1));
                        controls.child().build(|ui: Ui<'_>| {
                            choices(
                                ui,
                                "layout",
                                &mut canvas.layout,
                                &[
                                    (" Flex ", CanvasLayout::Flex),
                                    (" Wrap ", CanvasLayout::Wrap),
                                    (" Grid ", CanvasLayout::Grid),
                                ],
                            );
                        });
                        if matches!(canvas.layout, CanvasLayout::Flex | CanvasLayout::Wrap) {
                            controls.child().build(|ui: Ui<'_>| {
                                choices(
                                    ui,
                                    "axis",
                                    &mut canvas.axis,
                                    &[(" Horz ", Axis::Horizontal), (" Vert ", Axis::Vertical)],
                                );
                            });
                            controls.child().build(|ui: Ui<'_>| {
                                choices(
                                    ui,
                                    "justify",
                                    &mut canvas.justify,
                                    &[
                                        (" Start ", Justify::Start),
                                        (" Center ", Justify::Center),
                                        (" End ", Justify::End),
                                        (" Between ", Justify::SpaceBetween),
                                        (" Around ", Justify::SpaceAround),
                                        (" Even ", Justify::SpaceEvenly),
                                    ],
                                );
                            });
                            controls.child().build(|ui: Ui<'_>| {
                                choices(
                                    ui,
                                    "align",
                                    &mut canvas.align,
                                    &[
                                        (" Start ", Align::Start),
                                        (" Center ", Align::Center),
                                        (" End ", Align::End),
                                        (" Stretch ", Align::Stretch),
                                    ],
                                );
                            });
                            controls.child().build(|ui: Ui<'_>| {
                                choices(
                                    ui,
                                    "sizing",
                                    &mut canvas.sizing,
                                    &[
                                        (" Fixed ", ItemSizing::Fixed),
                                        (" Fit ", ItemSizing::Fit),
                                        (" Grow ", ItemSizing::Grow),
                                    ],
                                );
                            });
                        }
                        controls.child().build(|ui: Ui<'_>| {
                            choices(
                                ui,
                                "zoom",
                                &mut canvas.zoom,
                                &[(" 75% ", 0.75), (" 100% ", 1.0), (" 125% ", 1.25)],
                            );
                        });
                        controls.child().build(|ui: Ui<'_>| {
                            choices(
                                ui,
                                "gap",
                                &mut canvas.gap_steps,
                                &[(" 0 ", 0), (" 1 ", 1), (" 2 ", 2), (" 3 ", 3)],
                            );
                        });
                        controls.child().build(|ui: Ui<'_>| {
                            choices(
                                ui,
                                "padding",
                                &mut canvas.padding_steps,
                                &[(" 0 ", 0), (" 1 ", 1), (" 2 ", 2), (" 3 ", 3)],
                            );
                        });
                        controls.child().build(|ui: Ui<'_>| {
                            choices(
                                ui,
                                "transition",
                                &mut canvas.transition,
                                &[
                                    (" Off ", Transition::Off),
                                    (" Spring ", Transition::Spring),
                                    (" Tween ", Transition::Tween),
                                ],
                            );
                        });
                    })
                    .scrollbar(scroll_track, scroll_thumb);
            })
            .divider(split_divider)
            .second(|ui| {
                let mut preview = ui.layout(flex::column()).pad(1);
                preview.insert(panel(colors::SURFACE, " preview "));
                {
                    let mut viewport = preview
                        .child()
                        .item(flex::item().grow())
                        .layout(flex::column())
                        .clip(0)
                        .pad(1);
                    viewport.insert(Block::new().background(colors::TRACK));
                    Resize::new(resize)
                        .begin(viewport.child())
                        .content(|ui| ui.build(Canvas { config: *canvas }))
                        .grip(draw_grip);
                }
            });
    }
}

struct TextPage {
    input_state: TextInputState,
    area_state: TextInputState,
    sample: String,
    sample_spans: Vec<Span>,
    resize: ResizeState,
    attributes: TextAttributes,
    wrap: TextWrap,
    overflow: TextOverflow,
    horizontal: HorizontalAlign,
    vertical: VerticalAlign,
    max_lines: Option<u16>,
    split: SplitState,
}

impl Default for TextPage {
    fn default() -> Self {
        let mut sample = String::new();
        let mut sample_spans = Vec::new();
        for (value, style) in [
            ("The TUI renderer lays out ", SpanStyle::new()),
            (
                "rich text",
                SpanStyle::new().color(colors::ACCENT).attributes(TextAttributes::BOLD),
            ),
            (
                " as one paragraph. Style boundaries do not change wrapping, alignment, or measurement. Toggle the controls to combine attributes across every span while ",
                SpanStyle::new(),
            ),
            (
                "individual spans",
                SpanStyle::new()
                    .color(colors::SECTION)
                    .attributes(TextAttributes::UNDERLINE),
            ),
            (
                " retain their own emphasis and the words continue flowing through the same layout.",
                SpanStyle::new(),
            ),
        ] {
            let start = sample.len();
            sample.push_str(value);
            sample_spans.push(Span::new(start..sample.len()).style(style));
        }
        Self {
            input_state: TextInputState::default(),
            area_state: TextInputState::default(),
            sample,
            sample_spans,
            resize: ResizeState::new().size(Size::new(64, 16)),
            attributes: TextAttributes::NONE,
            wrap: TextWrap::Word,
            overflow: TextOverflow::Clip,
            horizontal: HorizontalAlign::Left,
            vertical: VerticalAlign::Top,
            max_lines: None,
            split: SplitState::new().extent(40),
        }
    }
}

impl Widget<TuiContext> for &mut TextPage {
    type Response = ();

    fn build(self, ui: Ui<'_>) {
        let TextPage {
            input_state,
            area_state,
            sample,
            sample_spans,
            resize: text_resize,
            attributes: text_attributes,
            wrap: text_wrap,
            overflow: text_overflow,
            horizontal: text_horizontal,
            vertical: text_vertical,
            max_lines: text_max_lines,
            split: split_state,
        } = self;
        let mut body = ui.layout(flex::row());
        Split::new(split_state)
            .begin(body.child().item(flex::item().grow()))
            .first(|ui| {
                let mut controls = ui.layout(flex::column().gap(1)).pad(1);
                controls.insert(panel(colors::SURFACE, " config "));
                controls.child().build(|ui: Ui<'_>| {
                    let mut group = ui.layout(flex::column());
                    group.child().insert(Text::new("attributes").color(colors::TEXT_MUTED));
                    let mut toggles = group
                        .child()
                        .layout(wrap::horizontal().item_gap(1).run_gap(1).align(Align::Center));
                    for (label, attribute) in [
                        (" Bold ", TextAttributes::BOLD),
                        (" Dim ", TextAttributes::DIM),
                        (" Italic ", TextAttributes::ITALIC),
                        (" Underline ", TextAttributes::UNDERLINE),
                        (" Blink ", TextAttributes::BLINK),
                        (" Inverse ", TextAttributes::INVERSE),
                        (" Hidden ", TextAttributes::HIDDEN),
                        (" Strikethrough ", TextAttributes::STRIKETHROUGH),
                    ]
                    .into_iter()
                    {
                        let selected = text_attributes.contains(attribute);
                        if toggles.child().build(Button::new(label, selected)) {
                            text_attributes.set(attribute, !selected);
                        }
                    }
                });
                controls.child().build(|ui: Ui<'_>| {
                    choices(
                        ui,
                        "wrap",
                        text_wrap,
                        &[
                            (" None ", TextWrap::None),
                            (" Word ", TextWrap::Word),
                            (" Character ", TextWrap::Character),
                        ],
                    );
                });
                controls.child().build(|ui: Ui<'_>| {
                    choices(
                        ui,
                        "overflow",
                        text_overflow,
                        &[(" Clip ", TextOverflow::Clip), (" Ellipsis ", TextOverflow::Ellipsis)],
                    );
                });
                controls.child().build(|ui: Ui<'_>| {
                    choices(
                        ui,
                        "horizontal",
                        text_horizontal,
                        &[
                            (" Left ", HorizontalAlign::Left),
                            (" Center ", HorizontalAlign::Center),
                            (" Right ", HorizontalAlign::Right),
                        ],
                    );
                });
                controls.child().build(|ui: Ui<'_>| {
                    choices(
                        ui,
                        "vertical",
                        text_vertical,
                        &[
                            (" Top ", VerticalAlign::Top),
                            (" Center ", VerticalAlign::Center),
                            (" Bottom ", VerticalAlign::Bottom),
                        ],
                    );
                });
                controls.child().build(|ui: Ui<'_>| {
                    choices(
                        ui,
                        "max lines",
                        text_max_lines,
                        &[(" All ", None), (" 3 ", Some(3)), (" 6 ", Some(6))],
                    );
                });
            })
            .divider(split_divider)
            .second(|ui| {
                let mut preview = ui.layout(flex::column().gap(1)).pad(1);
                {
                    let mut input_preview = preview.child().item(flex::item().width(Sizing::grow()).height(3));
                    input_preview.insert(panel(colors::TRACK, " input "));
                    input_preview.build(
                        TextInput::new(input_state)
                            .placeholder("type here")
                            .padding(Sides::all(1))
                            .color(colors::TEXT)
                            .placeholder_color(colors::TEXT_DIM)
                            .selection_background(colors::SELECTED)
                            .cursor_background(colors::ACCENT_DARK),
                    );
                }
                {
                    let mut area_preview = preview.child().item(flex::item().width(Sizing::grow()).height(6));
                    area_preview.insert(panel(colors::TRACK, " text area "));
                    area_preview.build(
                        TextInput::new(area_state)
                            .multiline(true)
                            .placeholder("type a few lines")
                            .padding(Sides::all(1))
                            .color(colors::TEXT)
                            .placeholder_color(colors::TEXT_DIM)
                            .selection_background(colors::SELECTED)
                            .cursor_background(colors::ACCENT_DARK),
                    );
                }
                {
                    let mut resizable = preview.child().item(flex::item().grow()).layout(()).pad(1);
                    resizable.insert(panel(colors::SURFACE, " text "));
                    let mut viewport = resizable.child().layout(flex::column()).clip(0);
                    viewport.insert(Block::new().background(colors::TRACK));
                    let mut options = TextOptions::new()
                        .wrap(*text_wrap)
                        .overflow(*text_overflow)
                        .horizontal_align(*text_horizontal)
                        .vertical_align(*text_vertical);
                    if let Some(max_lines) = *text_max_lines {
                        options = options.max_lines(max_lines);
                    }
                    Resize::new(text_resize)
                        .begin(viewport.child())
                        .content(|ui| {
                            let mut paragraph = ui.layout(flex::column()).clip(0).pad(1);
                            paragraph.insert(
                                Block::new()
                                    .background(colors::CANVAS)
                                    .border(Border::new(colors::CANVAS_BORDER).style(BorderStyle::Rounded)),
                            );
                            paragraph.child().item(flex::item().grow()).insert(
                                RichText::new(sample, sample_spans)
                                    .color(colors::TEXT)
                                    .attributes(*text_attributes)
                                    .options(options),
                            );
                        })
                        .grip(draw_grip);
                }
            });
    }
}

struct WidgetsPage {
    sparkline: Vec<u64>,
    bars: Vec<(&'static str, u64)>,
}

impl Default for WidgetsPage {
    fn default() -> Self {
        Self {
            sparkline: vec![0; 80],
            bars: vec![
                ("Mon", 32),
                ("Tue", 67),
                ("Wed", 45),
                ("Thu", 86),
                ("Fri", 58),
                ("Sat", 93),
                ("Sun", 74),
            ],
        }
    }
}

impl Widget<TuiContext> for &mut WidgetsPage {
    type Response = ();

    fn build(self, mut ui: Ui<'_>) {
        let phase = ui.animate_loop(Tween::new(3.0, Easing::LINEAR));
        let ratio = (phase * std::f32::consts::TAU).sin() * 0.25 + 0.5;
        for (x, value) in self.sparkline.iter_mut().enumerate() {
            *value = (((x as f32 * 0.24 + phase * std::f32::consts::TAU).sin() + 1.0) * 50.0) as u64;
        }

        let mut body = ui.layout(flex::column().gap(1)).pad(1);
        body.insert(panel(colors::SURFACE, " widgets "));
        body.child().item(flex::item().width(Sizing::grow()).height(1)).insert(
            Gauge::new(ratio as f64)
                .filled(colors::ACCENT)
                .unfilled(colors::TRACK)
                .label_color(colors::SURFACE),
        );
        body.child().item(flex::item().height(5)).insert(
            Sparkline::new(&self.sparkline)
                .maximum(100)
                .color(colors::ACCENT)
                .background(colors::CANVAS),
        );
        body.child().item(flex::item().grow()).insert(
            BarChart::new(self.bars.iter().copied())
                .maximum(100)
                .bar_width(5)
                .gap(2)
                .color(colors::SECTION)
                .label_color(colors::TEXT_MUTED)
                .background(colors::CANVAS),
        );
    }
}

struct ScrollPage {
    demo: ScrollDemo<i32>,
    split: SplitState,
}

impl Default for ScrollPage {
    fn default() -> Self {
        Self {
            demo: ScrollDemo::default(),
            split: SplitState::new().extent(40),
        }
    }
}

impl Widget<TuiContext> for &mut ScrollPage {
    type Response = ();

    fn build(self, ui: Ui<'_>) {
        Split::new(&mut self.split)
            .begin(ui)
            .first(|ui| {
                let previous = (self.demo.axis, self.demo.count);
                let (current, offset) = self.demo.list.position();
                let (far_target, far_label) = self.demo.far_target();
                let mut sidebar = ui.layout(flex::column().gap(1)).pad(1);
                sidebar.insert(panel(colors::SURFACE, " scroll "));
                sidebar.child().build(|ui: Ui<'_>| {
                    choices(
                        ui,
                        "axis",
                        &mut self.demo.axis,
                        &[(" Vertical ", Axis::Vertical), (" Horizontal ", Axis::Horizontal)],
                    );
                });
                sidebar.child().build(|ui: Ui<'_>| {
                    choices(
                        ui,
                        "count",
                        &mut self.demo.count,
                        &[
                            (" 100 ", Some(100)),
                            (" 1k ", Some(1_000)),
                            (" 100k ", Some(100_000)),
                            (" Infinite ", None),
                        ],
                    );
                });
                sidebar.child().build(|ui: Ui<'_>| {
                    choices(
                        ui,
                        "animation",
                        &mut self.demo.transition,
                        &[
                            (" Off ", Transition::Off),
                            (" Spring ", Transition::Spring),
                            (" Tween ", Transition::Tween),
                        ],
                    );
                });
                if (self.demo.axis, self.demo.count) != previous {
                    self.demo.list = ScrollListState::default();
                }
                {
                    let mut group = sidebar.child().layout(flex::column());
                    group.child().insert(Text::new("navigate").color(colors::TEXT_MUTED));
                    let mut actions = group.child().layout(wrap::horizontal().item_gap(1).run_gap(1));
                    if actions.child().build(Button::new(" Top ", false)) {
                        self.demo.list.scroll_to(0, 0);
                    }
                    if actions.child().build(Button::new(" -5 ", false)) {
                        self.demo.list.scroll_to(current.saturating_sub(5), 0);
                    }
                    if actions.child().build(Button::new(" +5 ", false)) {
                        self.demo.list.scroll_to(current + 5, 0);
                    }
                    if actions.child().build(Button::new(far_label, false)) {
                        self.demo.list.scroll_to(far_target, 0);
                    }
                    if actions.child().build(Button::new(" Jump 0 ", false)) {
                        self.demo.list.jump_to(0, 0);
                    }
                }
                sidebar
                    .child()
                    .insert(Text::new(format_args!("row {current} · {offset}")).color(colors::TEXT_DIM));
            })
            .divider(split_divider)
            .second(|ui| {
                let mut frame = ui.layout(flex::column()).pad(1);
                frame.insert(panel(colors::SURFACE, " list "));
                let horizontal = self.demo.axis == Axis::Horizontal;
                let axis = self.demo.axis;
                let mut limits = Constraints {
                    min: Size::ZERO,
                    max: Size::uniform(i32::UNBOUNDED),
                };
                let extent = if horizontal { 12 } else { 3 };
                axis.set_extent(&mut limits.min, extent);
                axis.set_extent(&mut limits.max, extent);
                let (layout, padding) = if horizontal {
                    (flex::column().align(Align::Center).justify(Justify::Center), 0)
                } else {
                    (flex::row().align(Align::Center), 1)
                };
                let animation = self.demo.animation();
                let mut list = ScrollList::new(&mut self.demo.list)
                    .axis(axis)
                    .count(self.demo.count)
                    .animation(animation)
                    .minimum_thumb_extent(4)
                    .begin(frame.child().item(flex::item().grow()));
                while let Some((index, ui)) = list.next() {
                    let background = if index.is_multiple_of(2) {
                        colors::SURFACE_HIGH
                    } else {
                        colors::TRACK
                    };
                    let mut tile = ui.constrain(limits).layout(layout).pad(padding);
                    tile.insert(
                        Block::new()
                            .background(background)
                            .border(Border::new(colors::CANVAS_BORDER)),
                    );
                    tile.child().insert(
                        Text::new(format_args!("{index}"))
                            .color(colors::TEXT)
                            .attributes(TextAttributes::BOLD),
                    );
                }
                list.scrollbar(scroll_track, scroll_thumb);
            });
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Layout,
    Text,
    Widgets,
    Scroll,
    Drag,
}

fn draw_grip(ui: Ui<'_>, grip: ResizeGrip) {
    let marker = match grip.edge {
        ResizeEdge::Right => "║",
        ResizeEdge::Bottom => "═══",
        ResizeEdge::Corner => "╝",
    };
    let active = grip.hovered || grip.active;
    let color = if active {
        colors::ACCENT
    } else if grip.edge == ResizeEdge::Corner {
        colors::GRIP_CORNER
    } else {
        colors::GRIP
    };
    let mut grip = ui.layout(flex::row().align(Align::Center).justify(Justify::Center));
    grip.child().insert(Text::new(marker).color(color));
}

struct Button<'a> {
    label: &'a str,
    selected: bool,
}

impl<'a> Button<'a> {
    fn new(label: &'a str, selected: bool) -> Self {
        Self { label, selected }
    }
}

impl Widget<TuiContext> for Button<'_> {
    type Response = bool;

    fn build(self, mut ui: Ui<'_>) -> bool {
        let press = ui.interact(interact::press());
        draw_button(ui, self.label, self.selected, press);
        press.clicked
    }
}

fn draw_button(ui: Ui<'_>, label: impl AsRef<str>, selected: bool, press: interact::press::Response) {
    let block = if press.active {
        Block::new().background(colors::ACCENT_DARK)
    } else if selected {
        Block::new().background(colors::SELECTED)
    } else if press.hovered {
        Block::new().background(colors::SURFACE_HIGH)
    } else {
        Block::new()
    };
    let mut button = ui
        .layout(flex::row().align(Align::Center).justify(Justify::Center))
        .pad(Sides::x(1));
    button.insert(block);
    button
        .child()
        .insert(Text::new(label.as_ref().trim()).color(colors::TEXT));
}

fn choices<T: Copy + PartialEq>(ui: Ui<'_>, label: &str, selected: &mut T, options: &[(&str, T)]) {
    let mut group = ui.layout(flex::column());
    group.child().insert(Text::new(label).color(colors::TEXT_MUTED));
    group.child().build(select(
        selected,
        options,
        wrap::horizontal().item_gap(1).align(Align::Center),
        draw_button,
    ));
}

#[derive(Clone, Copy)]
struct Canvas {
    config: CanvasConfig,
}

impl Widget<TuiContext> for Canvas {
    type Response = ();

    fn build(self, mut ui: Ui<'_>) {
        let unit = Size::uniform(1);
        let background = Block::new()
            .background(colors::CANVAS)
            .border(Border::new(colors::CANVAS_BORDER).style(BorderStyle::Rounded));
        let padding = self.config.padding(unit);
        let gap = |axis| self.config.gap(axis, unit);
        let item_sizing = |index| self.config.item_sizing(index, unit);
        // items keep one key across layouts so they animate between them
        let items = ui.scope();
        match self.config.layout {
            CanvasLayout::Flex => {
                let mut canvas = ui
                    .layout(
                        flex::layout(self.config.axis)
                            .gap(gap(self.config.axis))
                            .align(self.config.align)
                            .justify(self.config.justify),
                    )
                    .clip(0)
                    .pad(padding);
                canvas.insert(background);
                for (index, spec) in ITEMS.into_iter().enumerate() {
                    let (width, height) = item_sizing(index);
                    canvas
                        .child_in(items, index)
                        .item(flex::item().width(width).height(height))
                        .build(|ui: Ui<'_>| {
                            canvas_item(ui, index, spec, self.config, unit);
                        });
                }
            }
            CanvasLayout::Wrap => {
                let cross = match self.config.axis {
                    Axis::Horizontal => Axis::Vertical,
                    Axis::Vertical => Axis::Horizontal,
                };
                let mut canvas = ui
                    .layout(
                        wrap::new(self.config.axis)
                            .item_gap(gap(self.config.axis))
                            .run_gap(gap(cross))
                            .align(self.config.align)
                            .justify(self.config.justify),
                    )
                    .clip(0)
                    .pad(padding);
                canvas.insert(background);
                for (index, spec) in ITEMS.into_iter().enumerate() {
                    let (width, height) = item_sizing(index);
                    canvas
                        .child_in(items, index)
                        .item(wrap::item().width(width).height(height))
                        .build(|ui: Ui<'_>| {
                            canvas_item(ui, index, spec, self.config, unit);
                        });
                }
            }
            CanvasLayout::Grid => {
                let grid = grid::new(5)
                    .column_gap(gap(Axis::Horizontal))
                    .row_gap(gap(Axis::Vertical));
                let mut canvas = ui.layout(grid).clip(0).pad(padding);
                canvas.insert(background);
                for (index, spec) in ITEMS.into_iter().enumerate() {
                    canvas
                        .child_in(items, index)
                        .item(
                            grid::item()
                                .row_span(spec.rows)
                                .column_span(spec.columns)
                                .height(i32::from_f32(3.0 * self.config.zoom)),
                        )
                        .build(|ui: Ui<'_>| {
                            canvas_item(ui, index, spec, self.config, unit);
                        });
                }
            }
        }
    }
}

fn canvas_item(ui: Ui<'_>, index: usize, spec: blit_demo::ItemSpec, config: CanvasConfig, unit: Size<i32>) {
    let mut item = ui.layout(flex::column().align(Align::Center).justify(Justify::Center));
    item.insert(Block::new().background(colors::ITEMS[index]));
    if let Some(motion) = config.transition.motion() {
        item = item.motion(motion);
    }
    item.child().insert(
        Text::new(spec.label)
            .color(colors::TEXT)
            .attributes(TextAttributes::BOLD),
    );
    if let Some(anchor) = spec.badge {
        let canvas = item.parent_id();
        let item_id = item.id();
        let mut badge = item
            .place(
                item_id,
                absolute::place()
                    .target_anchor(anchor)
                    .child_anchor(Anchor::Center)
                    .width(unit.width * 2)
                    .height(unit.height),
            )
            .parent(canvas)
            .z_index(1)
            .layout(flex::row().align(Align::Center).justify(Justify::Center));
        badge.insert(Block::new().background(colors::ACCENT_DARK));
        badge.child().insert(Text::new("A").color(colors::TEXT));
    }
}

fn split_divider(ui: Ui<'_>, divider: SplitDivider) {
    let active = divider.hovered || divider.active;
    let mut row = ui.layout(flex::row().align(Align::Center).justify(Justify::Center));
    row.child()
        .insert(Text::new("⠿").color(if active { colors::ACCENT } else { colors::TEXT_DIM }));
}

// its minimum size is the scrollbar thickness
fn scroll_track(ui: Ui<'_>) {
    let mut ui = ui.constrain(Constraints {
        min: Size::uniform(1),
        max: Size::uniform(i32::UNBOUNDED),
    });
    ui.insert(Block::new().background(colors::TRACK));
}

fn scroll_thumb(mut ui: Ui<'_>, active: bool) {
    ui.insert(Block::new().background(if active { colors::ACCENT } else { colors::ACCENT_DARK }));
}

fn panel(background: Color, title: &str) -> Block<'_> {
    Block::new()
        .background(background)
        .border(Border::new(colors::BORDER).style(BorderStyle::Rounded))
        .title(Title::new(title).color(colors::ACCENT).attributes(TextAttributes::BOLD))
}

mod colors {
    use blit_tui::color::Color;

    pub const BACKGROUND: Color = Color::Reset;
    pub const SURFACE: Color = Color::BLACK;
    pub const SURFACE_HIGH: Color = Color::DARK_GRAY;
    pub const TRACK: Color = Color::BLACK;
    pub const SELECTED: Color = Color::BLUE;
    pub const CANVAS: Color = Color::BLACK;
    pub const CANVAS_BORDER: Color = Color::GRAY;
    pub const GRIP: Color = Color::CYAN;
    pub const GRIP_CORNER: Color = Color::LIGHT_CYAN;
    pub const BORDER: Color = Color::DARK_GRAY;
    pub const TEXT: Color = Color::WHITE;
    pub const TEXT_MUTED: Color = Color::GRAY;
    pub const TEXT_DIM: Color = Color::DARK_GRAY;
    pub const SECTION: Color = Color::LIGHT_BLUE;
    pub const ACCENT: Color = Color::LIGHT_CYAN;
    pub const ACCENT_DARK: Color = Color::CYAN;
    pub const ITEMS: [Color; 10] = [
        Color::BLUE,
        Color::GREEN,
        Color::YELLOW,
        Color::MAGENTA,
        Color::RED,
        Color::CYAN,
        Color::LIGHT_BLUE,
        Color::LIGHT_GREEN,
        Color::LIGHT_MAGENTA,
        Color::LIGHT_RED,
    ];
}
