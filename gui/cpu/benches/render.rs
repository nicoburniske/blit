use std::{hint::black_box, time::Duration};

use blit::{Fit, LogicalSize, Scope, Size, Tree, Ui, input::Input};
use blit_cpu::{Renderer, RendererConfig, Scanline, VecBuffer, Xrgb8888};
use blit_gui::{
    color::Color,
    damage::{DamageTracker, command::CommandDiff, tile::TileDamage},
    path::{Cap, Join, PathBuilder, Stroke},
    rectangle::Rectangle,
    shadow::Shadow,
    style::{Border, GradientStop, LinearGradient},
    text::{FontId, Text, TextOptions, TextOverflow, TextStyle, TextWrap},
};
use blit_text_parley::parley::{FontFamilyName, fontique::Blob};
use blit_widget::{
    layout::{
        Sizing,
        absolute::{self, Anchor},
        flex, grid,
    },
    scroll::{Scroll, ScrollState},
};

#[global_allocator]
static ALLOC: divan::AllocProfiler = divan::AllocProfiler::system();

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;

const PARAGRAPH: &str = "blit builds the full interface tree every frame without retained widget state, \
    resolving layout and damage so only changed tiles repaint on the cpu.";

fn main() {
    divan::main()
}

/// full text heavy page redrawn every frame
#[divan::bench]
fn text_page_full(bencher: divan::Bencher) {
    let mut renderer = make_renderer(1024, 1024 * 1024);
    let mut tree = Tree::new(LogicalSize::new(WIDTH as f32, HEIGHT as f32));
    let lines: Vec<String> = (0..64)
        .map(|i| format!("row {i:03}  status=ok  latency=0.{:02}ms  {PARAGRAPH}", (i * 17) % 99))
        .collect();
    run_text_page(&mut tree, &mut renderer, &lines, 0, 0);
    bencher.bench_local(|| {
        run_text_page(&mut tree, &mut renderer, &lines, 0, 0);
        black_box(renderer.buffer().pixels().len());
    });
}

/// same text heavy page with partial damage and one changing counter
#[divan::bench]
fn text_page_partial(bencher: divan::Bencher) {
    let mut renderer = make_renderer(1024, 1024 * 1024);
    let mut tree = Tree::new(LogicalSize::new(WIDTH as f32, HEIGHT as f32));
    let lines: Vec<String> = (0..64)
        .map(|i| format!("row {i:03}  status=ok  latency=0.{:02}ms  {PARAGRAPH}", (i * 17) % 99))
        .collect();
    let mut frame = 0u64;
    run_text_page(&mut tree, &mut renderer, &lines, frame, 0);
    bencher.bench_local(|| {
        frame += 1;
        run_text_page(&mut tree, &mut renderer, &lines, frame, 1);
        black_box(renderer.buffer().pixels().len());
    });
}

/// scrolling text window under cache pressure
#[divan::bench]
fn text_scroll_churn(bencher: divan::Bencher) {
    // budget fits the 36 visible rows plus header while evicting scrolled off lines
    let mut renderer = make_renderer(48, 256 * 1024);
    let mut tree = Tree::new(LogicalSize::new(WIDTH as f32, HEIGHT as f32));
    let pool: Vec<String> = (0..600u32)
        .map(|i| {
            format!(
                "[{i:04}] commit {:08x}  author=user{:02}  message: updated tile damage pass and text cache #{i}",
                i.wrapping_mul(2654435761u32),
                i % 24
            )
        })
        .collect();
    let mut offset = 0usize;
    let body = TextStyle::new().size(13.0).color(Color::rgb(220, 224, 232));
    let header = TextStyle::new().size(15.0).color(Color::rgb(245, 247, 252));
    let draw = |tree: &mut Tree<_>, renderer: &mut BenchRenderer, offset: usize, age: u8| {
        tree.build(renderer, Duration::ZERO, Input::None, |ui: Ui<'_, _>| {
            let mut root = ui.layout(flex::column().gap(4.0)).pad(12.0);
            root.insert(Rectangle::new().background(Color::rgb(18, 20, 26)));
            root.child()
                .insert(Text::new("activity log: hot chrome header").style(header));
            for row in 0..36 {
                let index = (offset + row) % pool.len();
                root.child()
                    .key(Scope::ROOT, index)
                    .insert(Text::new(&pool[index]).style(body));
            }
        });
        tree.layout(renderer);
        tree.paint(renderer, Renderer::push_clip, Renderer::pop_clip);
        renderer.render(age);
    };
    draw(&mut tree, &mut renderer, 0, 0);
    bencher.bench_local(|| {
        offset = (offset + 4) % pool.len();
        draw(&mut tree, &mut renderer, offset, 1);
        black_box(renderer.buffer().pixels().len());
    });
}

/// grid of rounded bordered cards with shadows and ellipsized wrapped text
#[divan::bench]
fn text_cards_ellipsized(bencher: divan::Bencher) {
    let mut renderer = make_renderer(1024, 1024 * 1024);
    let mut tree = Tree::new(LogicalSize::new(WIDTH as f32, HEIGHT as f32));
    let titles: Vec<String> = (0..24).map(|i| format!("card {i:02}: rendering metrics")).collect();
    let title_style = TextStyle::new().size(14.0).color(Color::rgb(240, 244, 250));
    let body_style = TextStyle::new().size(12.0).color(Color::rgb(170, 178, 192));
    let options = TextOptions::new()
        .wrap(TextWrap::Word)
        .overflow(TextOverflow::Ellipsis)
        .max_lines(Some(2));
    let draw = |tree: &mut Tree<_>, renderer: &mut BenchRenderer| {
        tree.build(renderer, Duration::ZERO, Input::None, |ui: Ui<'_, _>| {
            let mut root = ui.layout(grid::new(4).gap(12.0)).pad(16.0);
            root.insert(Rectangle::new().background(Color::rgb(16, 18, 24)));
            for title in &titles {
                let mut card = root.child().layout(flex::column().gap(6.0)).pad(10.0);
                card.insert(
                    Shadow::new(Color::rgba(0, 0, 0, 90))
                        .blur(10.0)
                        .offset(blit::LogicalPoint::new(0.0, 4.0))
                        .radius(8.0),
                );
                card.insert(
                    Rectangle::new()
                        .background(Color::rgb(28, 31, 40))
                        .border(Border::new(1.0, Color::rgb(52, 58, 72)))
                        .radius(8.0),
                );
                card.child().insert(Text::new(title).style(title_style));
                card.child()
                    .item(flex::item().width(Sizing::grow()))
                    .insert(Text::new(PARAGRAPH).style(body_style).options(options));
            }
        });
        tree.layout(renderer);
        tree.paint(renderer, Renderer::push_clip, Renderer::pop_clip);
        renderer.render(0);
    };
    draw(&mut tree, &mut renderer);
    bencher.bench_local(|| {
        draw(&mut tree, &mut renderer);
        black_box(renderer.buffer().pixels().len());
    });
}

/// portrait settings list scrolling inside a rounded clip under gradient fade masks
#[divan::bench]
fn scroll_settings(bencher: divan::Bencher) {
    scroll_page(bencher, TileDamage::new(32));
}

/// same settings list with per command damage
#[divan::bench]
fn scroll_settings_diff(bencher: divan::Bencher) {
    scroll_page(bencher, CommandDiff::default());
}

fn scroll_page<D: DamageTracker>(bencher: divan::Bencher, damage: D) {
    const SIZE: (f32, f32) = (480.0, 800.0);
    const FADE: [GradientStop; 2] = [
        GradientStop::new(0.0, Color::rgb(24, 26, 32)),
        GradientStop::new(1.0, Color::rgba(24, 26, 32, 0)),
    ];
    const FADE_UP: [GradientStop; 2] = [
        GradientStop::new(0.0, Color::rgba(24, 26, 32, 0)),
        GradientStop::new(1.0, Color::rgb(24, 26, 32)),
    ];
    let mut renderer = make_renderer(1024, 1024 * 1024).damage_tracker(damage);
    *renderer.buffer_mut() = VecBuffer::new(SIZE.0 as usize, SIZE.1 as usize);
    let mut tree = Tree::new(LogicalSize::new(SIZE.0, SIZE.1));
    let mut state = ScrollState::new();
    let labels: Vec<String> = (0..40).map(|i| format!("setting {i:02}")).collect();
    let label = TextStyle::new().size(16.0).color(Color::rgb(230, 232, 238));
    let draw = |tree: &mut Tree<_>,
                renderer: &mut Renderer<VecBuffer<Xrgb8888>, Scanline, D>,
                state: &mut ScrollState<f32>,
                age: u8| {
        tree.build(renderer, Duration::ZERO, Input::None, |ui: Ui<'_, _>| {
            let mut root = ui.layout(flex::column().gap(8.0)).pad(12.0);
            root.insert(Rectangle::new().background(Color::rgb(12, 13, 16)));
            root.child().insert(Text::new("settings").style(label));
            let mut frame = root.child().item(flex::item().grow()).ui();
            frame.clip_rounded(16.0);
            let id = frame.id();
            let mut frame = frame.layout(flex::column());
            frame.insert(Rectangle::new().background(Color::rgb(24, 26, 32)));
            for (anchor, stops) in [(Anchor::TopLeft, &FADE), (Anchor::BottomLeft, &FADE_UP)] {
                let mut mask = frame.child().place(
                    id,
                    absolute::place()
                        .target_anchor(anchor)
                        .child_anchor(anchor)
                        .width(absolute::Sizing::full())
                        .height(24.0),
                );
                mask.z_index(1);
                mask.insert(Rectangle::new().background(LinearGradient::new(stops).angle(90.0)));
            }
            let scroll = Scroll::new(&mut *state).begin(frame.child().item(flex::item().grow()).ui());
            let mut list = scroll.content().layout(flex::column().gap(8.0)).pad(12.0);
            for (row, text) in labels.iter().enumerate() {
                let mut card = list
                    .child()
                    .item(flex::item().width(Sizing::grow()))
                    .layout(flex::row().gap(12.0))
                    .pad(12.0);
                card.insert(
                    Rectangle::new()
                        .background(Color::rgb(36, 39, 48))
                        .border(Border::new(1.0, Color::rgb(56, 60, 72)))
                        .radius(12.0),
                );
                card.child()
                    .item(flex::item().width(Sizing::grow()))
                    .insert(Text::new(text).style(label));
                match row % 3 {
                    // switch track with knob
                    0 => {
                        let mut track = card.child().layout(flex::row()).pad(2.0);
                        track.insert(Rectangle::new().background(Color::rgb(64, 140, 255)).radius(12.0));
                        track.child().ui().fit(Fit::exact(Size::new(20.0, 0.0)));
                        let mut knob = track.child().ui();
                        knob.fit(Fit::exact(Size::new(20.0, 20.0)));
                        knob.insert(Rectangle::new().background(Color::rgb(250, 250, 250)).radius(10.0));
                    }
                    // checkbox with a stroked check
                    1 => {
                        let mut check = card.child().ui();
                        check.fit(Fit::exact(Size::new(22.0, 22.0)));
                        check.insert(
                            Rectangle::new()
                                .background(Color::rgb(64, 140, 255))
                                .border(Border::new(2.0, Color::rgb(90, 160, 255)))
                                .radius(5.0),
                        );
                        check.paint(|cx, area| {
                            let mut path = PathBuilder::new();
                            path.move_to(area.x + 5.0, area.y + 11.0)
                                .line_to(area.x + 9.5, area.y + 15.5)
                                .line_to(area.x + 17.0, area.y + 7.0);
                            path.path()
                                .fill(Color::rgb(255, 255, 255))
                                .stroke(Stroke::new(2.5).cap(Cap::Round).join(Join::Round))
                                .paint(cx.platform_mut());
                        });
                    }
                    // button
                    _ => {
                        let mut button = card.child().layout(flex::row()).pad(6.0);
                        button.insert(Rectangle::new().background(Color::rgb(70, 76, 92)).radius(8.0));
                        button.child().insert(Text::new("edit").style(label));
                    }
                }
            }
        });
        tree.layout(renderer);
        tree.paint(renderer, Renderer::push_clip, Renderer::pop_clip);
        renderer.render(age);
    };
    draw(&mut tree, &mut renderer, &mut state, 0);
    draw(&mut tree, &mut renderer, &mut state, 1);
    let mut offset = 0.0;
    bencher.bench_local(|| {
        offset = (offset + 3.0) % 1600.0;
        state.jump_to(offset);
        draw(&mut tree, &mut renderer, &mut state, 1);
        black_box(renderer.buffer().pixels().len());
    });
}

#[divan::bench]
fn paths_heavy(bencher: divan::Bencher<'_, '_>) {
    let mut renderer = make_renderer(16, 16);
    *renderer.buffer_mut() = VecBuffer::new(480, 800);
    let mut vcap = PathBuilder::new();
    vcap.move_to(12.0, 700.0)
        .line_to(12.0, 740.0)
        .quad_to(12.0, 758.0, 32.0, 762.0)
        .line_to(240.0, 788.0)
        .line_to(448.0, 762.0)
        .quad_to(468.0, 758.0, 468.0, 740.0)
        .line_to(468.0, 700.0)
        .close();
    let mut icons = Vec::new();
    for i in 0..24 {
        let x = 24.0 + (i % 6) as f32 * 74.0;
        let y = 30.0 + (i / 6) as f32 * 80.0;
        let mut p = PathBuilder::new();
        p.move_to(x + 12.0, y + 21.0)
            .cubic_to(x + 4.0, y + 15.0, x + 2.0, y + 8.0, x + 6.0, y + 4.0)
            .cubic_to(x + 9.0, y + 1.0, x + 12.0, y + 4.0, x + 12.0, y + 7.0)
            .cubic_to(x + 12.0, y + 4.0, x + 15.0, y + 1.0, x + 18.0, y + 4.0)
            .cubic_to(x + 22.0, y + 8.0, x + 20.0, y + 15.0, x + 12.0, y + 21.0)
            .close();
        icons.push(p);
    }
    let mut shapes = Vec::new();
    for i in 0..12 {
        let x = 24.0 + (i % 4) as f32 * 112.0;
        let y = 370.0 + (i / 4) as f32 * 100.0;
        let mut p = PathBuilder::new();
        p.move_to(x + 45.0, y)
            .cubic_to(x + 90.0, y + 10.0, x + 90.0, y + 70.0, x + 45.0, y + 80.0)
            .line_to(x + 45.0, y + 55.0)
            .quad_to(x + 20.0, y + 40.0, x + 45.0, y + 25.0)
            .close();
        shapes.push(p);
    }
    bencher.bench_local(|| {
        Rectangle::new()
            .background(Color::rgb(18, 20, 26))
            .paint(blit::LogicalRect::new(0.0, 0.0, 480.0, 800.0), &mut renderer);
        vcap.path().fill(Color::rgb(28, 30, 36)).paint(&mut renderer);
        vcap.path()
            .fill(Color::rgb(70, 74, 84))
            .stroke(Stroke::new(2.0).cap(Cap::Round).join(Join::Round))
            .paint(&mut renderer);
        for icon in &icons {
            icon.path()
                .fill(Color::rgb(240, 242, 248))
                .stroke(Stroke::new(2.0).cap(Cap::Round).join(Join::Round))
                .paint(&mut renderer);
        }
        for shape in &shapes {
            shape.path().fill(Color::rgb(64, 140, 255)).paint(&mut renderer);
        }
        renderer.render(0);
        black_box(renderer.buffer().pixels().len());
    });
}

#[divan::bench]
fn paths_large(bencher: divan::Bencher<'_, '_>) {
    // screen sized paths span many accumulation bands
    let mut renderer = make_renderer(16, 16);
    *renderer.buffer_mut() = VecBuffer::new(WIDTH, HEIGHT);
    let mut blob = PathBuilder::new();
    blob.circle(640.0, 360.0, 340.0);
    blob.circle(640.0, 360.0, 180.0);
    let mut wave = PathBuilder::new();
    wave.move_to(0.0, 360.0);
    for i in 0..64 {
        let x = i as f32 * 20.0;
        let y = if i % 2 == 0 { 40.0 } else { 680.0 };
        wave.quad_to(x + 10.0, y, x + 20.0, 360.0);
    }
    bencher.bench_local(|| {
        Rectangle::new().background(Color::rgb(18, 20, 26)).paint(
            blit::LogicalRect::new(0.0, 0.0, WIDTH as f32, HEIGHT as f32),
            &mut renderer,
        );
        blob.path()
            .fill(Color::rgb(64, 140, 255))
            .rule(blit_gui::path::FillRule::EvenOdd)
            .paint(&mut renderer);
        wave.path()
            .fill(Color::rgb(240, 242, 248))
            .stroke(Stroke::new(6.0).cap(Cap::Round).join(Join::Round))
            .paint(&mut renderer);
        renderer.render(0);
        black_box(renderer.buffer().pixels().len());
    });
}

type BenchRenderer = Renderer<VecBuffer<Xrgb8888>, Scanline>;

fn run_text_page(tree: &mut Tree<BenchRenderer>, renderer: &mut BenchRenderer, lines: &[String], frame: u64, age: u8) {
    let header_style = TextStyle::new().size(16.0).color(Color::rgb(244, 246, 250));
    let body_style = TextStyle::new().size(12.0).color(Color::rgb(205, 212, 224));
    let body_options = TextOptions::new().wrap(TextWrap::Word);
    tree.build(renderer, Duration::ZERO, Input::None, |ui: Ui<'_, _>| {
        let mut root = ui.layout(flex::column().gap(4.0)).pad(12.0);
        root.insert(Rectangle::new().background(Color::rgb(18, 20, 26)));

        {
            let mut top = root.child().layout(flex::row().gap(16.0));
            top.child()
                .insert(Text::new("blit text frame benchmark").style(header_style));
            top.child()
                .insert(Text::new(format_args!("frame {frame:06}")).style(header_style));
        }

        let mut columns = root.child().item(flex::item().grow()).layout(flex::row().gap(12.0));
        for chunk in lines.chunks(32) {
            let mut col = columns
                .child()
                .item(flex::item().width(Sizing::grow()))
                .layout(flex::column().gap(2.0));
            for line in chunk {
                col.child()
                    .item(flex::item().width(Sizing::grow()))
                    .insert(Text::new(line).style(body_style).options(body_options));
            }
        }
    });
    tree.layout(renderer);
    tree.paint(renderer, Renderer::push_clip, Renderer::pop_clip);
    renderer.render(age);
}

fn make_renderer(text_cache: usize, glyph_cache: usize) -> BenchRenderer {
    let mut text = blit_text_parley::Backend::default().cache_capacity(text_cache);
    let family = std::env::var("BLIT_TEST_FONT")
        .ok()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| {
            let registered = text
                .fonts
                .collection
                .register_fonts(Blob::new(std::sync::Arc::new(bytes)), None);
            Some(FontFamilyName::Named(
                text.fonts
                    .collection
                    .family_name(registered.first()?.0)?
                    .to_owned()
                    .into(),
            ))
        })
        .unwrap_or_else(|| FontFamilyName::named("monospace"));
    let text = text.font(FontId::default(), [family]);
    Renderer::new(
        VecBuffer::new(WIDTH, HEIGHT),
        Box::new(text),
        RendererConfig {
            glyph_cache_capacity: glyph_cache,
            ..RendererConfig::default()
        },
    )
    .strategy(Scanline::default())
}
