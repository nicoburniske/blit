use alloc::{vec, vec::Vec};
use core::{
    hash::{Hash, Hasher},
    ops::Range,
};

use blit::{HasFrameStore, LogicalRect, Paint, PhysicalRect, Scale2};
use blit_gui::{
    clear::Clear,
    color::Color,
    display_list::Compare,
    image::{Image, ImageData, ImageFit, ImageFormat, ImagePixels},
    mesh::{Mesh, MeshVertex},
    path::{Cap, FillRule, Join, PathBuilder, Stroke},
    rectangle::Rectangle,
    shadow::Shadow,
    style::{Border, BorderRadius, ConicGradient, Fill, GradientStop, LinearGradient},
    text::{FontId, FrameText, Span, TextStyle, TextSystem},
};
use blit_text_parley::parley::{
    FontContext, FontFamilyName,
    fontique::{Blob, Collection, CollectionOptions, SourceCache},
};

use super::*;

const SCALE: Scale2 = Scale2::IDENTITY;

#[test]
fn damage_compares_typed_inputs_and_hashes_only_visible_tiles() {
    use alloc::rc::Rc;
    use core::{
        cell::Cell,
        hash::{Hash, Hasher},
    };

    use blit_gui::display_list::Command;

    #[derive(Default)]
    struct Counts {
        hashes: Cell<usize>,
        comparisons: Cell<usize>,
    }

    #[derive(Clone)]
    struct Key(u8, Rc<Counts>);

    struct Keyed<T>(Key, T);

    impl<T: 'static> Compare for Keyed<T> {
        fn equal(a: &Self, _: &DisplayList, b: &Self, _: &DisplayList) -> bool {
            a.0 == b.0
        }
        fn hash(input: &Self, _: &DisplayList, state: &mut impl Hasher) {
            input.0.hash(state);
        }
    }

    impl PartialEq for Key {
        fn eq(&self, other: &Self) -> bool {
            self.1.comparisons.set(self.1.comparisons.get() + 1);
            self.0 == other.0
        }
    }

    impl Hash for Key {
        fn hash<H: Hasher>(&self, state: &mut H) {
            self.1.hashes.set(self.1.hashes.get() + 1);
            self.0.hash(state);
        }
    }

    #[derive(Default)]
    struct KeyRenderer;

    impl Render<Xrgb8888> for KeyRenderer {
        type Input = Key;
        type Prepared = u8;

        fn prepare(&mut self, key: &Key, _: &mut RenderContext<'_, Xrgb8888>) -> u8 {
            key.0
        }

        fn render(&mut self, value: &u8, cx: &mut RenderContext<'_, Xrgb8888>) {
            cx.for_each_span(|span| span.pixels.fill(Xrgb8888::from_rgb(*value, 0, 0)));
        }
    }

    struct KeyedRenderer<T>(core::marker::PhantomData<T>);

    impl<T> Default for KeyedRenderer<T> {
        fn default() -> Self {
            Self(Default::default())
        }
    }

    impl<T: 'static> Render<Xrgb8888> for KeyedRenderer<T> {
        type Input = Keyed<T>;
        type Prepared = ();
        fn prepare(&mut self, _: &Keyed<T>, _: &mut RenderContext<'_, Xrgb8888>) {}
        fn render(&mut self, _: &(), _: &mut RenderContext<'_, Xrgb8888>) {}
    }

    impl<B, S, D> Paint<Key, f32> for Renderer<B, S, D>
    where
        B: PixelBuffer<Pixel = Xrgb8888>,
        S: RenderStrategy<B>,
        D: DamageTracker,
    {
        fn paint(&mut self, bounds: LogicalRect, key: &Key) {
            self.record(bounds).push_render::<KeyRenderer>(key.clone(), None);
        }
    }

    impl<B, S, D, T> Paint<(Key, T), f32> for Renderer<B, S, D>
    where
        B: PixelBuffer<Pixel = Xrgb8888>,
        S: RenderStrategy<B>,
        D: DamageTracker,
        T: Clone + 'static,
    {
        fn paint(&mut self, bounds: LogicalRect, command: &(Key, T)) {
            self.record(bounds)
                .push_render::<KeyedRenderer<T>>(Keyed(command.0.clone(), command.1.clone()), None);
        }
    }

    fn check<D: DamageTracker>(damage: D, tiled: bool) {
        let mut renderer = new_renderer(VecBuffer::new(16, 8), renderer_config()).damage_tracker(damage);
        let visible = Rc::<Counts>::default();
        let hidden = Rc::<Counts>::default();
        let area = LogicalRect::new(0.0, 0.0, 8.0, 8.0);
        for (frame, value) in [32, 32, 64].into_iter().enumerate() {
            visible.hashes.set(0);
            visible.comparisons.set(0);
            hidden.hashes.set(0);
            renderer.paint(area, &Key(value, visible.clone()));
            renderer.paint(LogicalRect::new(32.0, 0.0, 8.0, 8.0), &Key(255, hidden.clone()));
            renderer.push_clip(LogicalRect::new(8.0, 0.0, 8.0, 8.0), BorderRadius::default());
            renderer.paint(area, &Key(255, hidden.clone()));
            renderer.pop_clip();
            assert_eq!(visible.hashes.get(), 0);
            assert_eq!(visible.comparisons.get(), 0);
            assert_eq!(hidden.hashes.get(), 0);
            renderer.render(1);
            assert_eq!(visible.hashes.get(), usize::from(tiled));
            assert_eq!(hidden.hashes.get(), 0);
            assert_eq!(visible.comparisons.get() > 0, !tiled && frame > 0);
            assert_eq!(renderer.buffer().pixels()[0], Xrgb8888::from_rgb(value, 0, 0));
        }
    }

    check(TileDamage::new(8), true);
    check(blit_gui::damage::command::CommandDiff::default(), false);

    let counts = Rc::<Counts>::default();
    let bounds = LogicalRect::new(0.0, 0.0, 8.0, 8.0);
    let mut left = new_renderer(VecBuffer::<Xrgb8888>::new(8, 8), renderer_config());
    let mut right = new_renderer(VecBuffer::<Xrgb8888>::new(8, 8), renderer_config());
    left.paint(bounds, &(Key(1, counts.clone()), 0u8));
    right.paint(bounds, &(Key(1, counts.clone()), 0u16));
    assert!(!left.context.list.equivalent(0, &right.context.list, 0));
    assert_eq!(counts.comparisons.get(), 0);
    assert_eq!(size_of::<Command>(), 48);
}

#[test]
fn draw_callbacks_rasterize_with_the_recorded_clip_and_track_changes() {
    fn draw(color: &Color, cx: &mut DrawContext<'_, Xrgb8888>) {
        let pixel = Xrgb8888::from_rgb(color.red, color.green, color.blue);
        cx.rasterize(pixel, |color, cx| {
            cx.for_each_span(|span| span.pixels.fill(*color));
        });
    }

    let mut renderer = new_renderer(VecBuffer::new(2, 1), renderer_config());
    let area = LogicalRect::new(0.0, 0.0, 2.0, 1.0);
    let clip = LogicalRect::new(1.0, 0.0, 1.0, 1.0);
    let black = Xrgb8888::from_rgb(0, 0, 0);
    for color in [Color::rgb(255, 0, 0), Color::rgb(0, 255, 0)] {
        renderer.push_clip(clip, BorderRadius::default());
        renderer.record(area).push(color, draw);
        renderer.pop_clip();
        renderer.render(1);
        let pixel = Xrgb8888::from_rgb(color.red, color.green, color.blue);
        assert_eq!(renderer.buffer().pixels(), &[black, pixel]);
    }
}

#[test]
fn renderers_keep_independent_state_and_configuration_invalidates_damage() {
    use alloc::rc::Rc;
    use core::cell::Cell;

    struct Fill<const VALUE: u8>(u8, usize, Rc<Cell<usize>>);

    impl<const VALUE: u8> Default for Fill<VALUE> {
        fn default() -> Self {
            Self(VALUE, 0, Rc::default())
        }
    }

    impl<const VALUE: u8> Drop for Fill<VALUE> {
        fn drop(&mut self) {
            self.2.set(self.2.get() + 1);
        }
    }

    impl<const VALUE: u8> Render<Xrgb8888> for Fill<VALUE> {
        type Input = ();
        type Prepared = ();
        fn prepare(&mut self, _: &(), _: &mut RenderContext<'_, Xrgb8888>) {}
        fn render(&mut self, _: &(), cx: &mut RenderContext<'_, Xrgb8888>) {
            let green = if cx.source().is_some() { self.0 } else { 0 };
            cx.for_each_span(|span| span.pixels.fill(Xrgb8888::from_rgb(self.0, green, 0)));
        }

        fn finish_frame(&mut self) {
            self.1 += 1;
        }
    }

    let drops = Rc::<Cell<usize>>::default();
    let mut renderer = new_renderer(VecBuffer::new(2, 1), renderer_config()).register(Fill::<0>(32, 0, drops.clone()));
    for (frame, red) in [32, 64, 96, 96].into_iter().enumerate() {
        if frame == 1 {
            renderer.configure::<Fill<0>>().0 = red;
        } else if frame == 2 {
            renderer = renderer.register(Fill::<0>(red, 0, drops.clone()));
        }
        renderer
            .record(LogicalRect::new(0.0, 0.0, 1.0, 1.0))
            .push_render::<Fill<0>>((), None);
        let mut recording = renderer.record(LogicalRect::default());
        recording.push_render::<Fill<1>>((), None);
        recording.push_render::<Fill<2>>((), None);
        recording.push_render::<Fill<3>>((), None);
        recording.push_render::<Fill<4>>((), None);
        renderer
            .record(LogicalRect::new(1.0, 0.0, 1.0, 1.0))
            .push_render::<Fill<16>>((), None);
        renderer.render(1);
        assert_eq!(
            renderer.buffer().pixels(),
            [Xrgb8888::from_rgb(red, 0, 0), Xrgb8888::from_rgb(16, 0, 0)]
        );
    }
    renderer.render(1);
    assert_eq!(renderer.configure::<Fill<16>>().1, 5);
    assert_eq!(drops.get(), 1);
    drop(renderer);
    assert_eq!(drops.get(), 2);

    let mut renderer = new_renderer(VecBuffer::new(64, 64), renderer_config());
    for pass in [false, true, true, false] {
        let mut recording = renderer.record(LogicalRect::new(40.0, 40.0, 1.0, 1.0));
        if pass {
            recording.push_pass::<Fill<16>>(());
        } else {
            recording.push_render::<Fill<16>>((), None);
        }
        renderer.render(1);
        assert_eq!(
            renderer.buffer().pixels()[40 * 64 + 40],
            Xrgb8888::from_rgb(16, if pass { 16 } else { 0 }, 0)
        );
        if pass {
            assert_eq!(renderer.context.snapshot.pixels.len(), 32 * 32);
            assert_eq!(renderer.context.snapshot.row(40, 40..41), &[Xrgb8888::background()]);
        }
    }
}

#[test]
#[should_panic(expected = "cannot replace a renderer during a frame")]
fn pending_commands_prevent_renderer_replacement() {
    let mut renderer = new_renderer(VecBuffer::<Xrgb8888>::new(8, 8), renderer_config());
    let shadow = Shadow::new(Color::BLACK);
    renderer.paint(LogicalRect::new(0.0, 0.0, 8.0, 8.0), &shadow);
    let _ = renderer.register(render::shadow::Renderer::default());
}

#[test]
fn custom_opaque_rectangles_skip_hidden_preparation_and_respect_clips() {
    use alloc::rc::Rc;
    use core::cell::Cell;

    #[derive(Clone)]
    struct Under(Rc<Cell<usize>>);

    impl Compare for Under {
        fn equal(_: &Self, _: &DisplayList, _: &Self, _: &DisplayList) -> bool {
            true
        }
        fn hash(_: &Self, _: &DisplayList, _: &mut impl Hasher) {}
    }

    #[derive(Clone)]
    struct Cover {
        area: PhysicalRect,
        value: u8,
        report: bool,
        prepares: Rc<Cell<usize>>,
    }

    impl Compare for Cover {
        fn equal(a: &Self, _: &DisplayList, b: &Self, _: &DisplayList) -> bool {
            a.area == b.area && a.value == b.value
        }
        fn hash(input: &Self, _: &DisplayList, state: &mut impl Hasher) {
            (input.value, input.area).hash(state);
        }
    }

    impl<B, S, D> Paint<Under, f32> for Renderer<B, S, D>
    where
        B: PixelBuffer<Pixel = Xrgb8888>,
        S: RenderStrategy<B>,
        D: DamageTracker,
    {
        fn paint(&mut self, bounds: LogicalRect, under: &Under) {
            self.record(bounds).push_render::<UnderRenderer>(under.clone(), None);
        }
    }

    #[derive(Default)]
    struct UnderRenderer;

    impl Render<Xrgb8888> for UnderRenderer {
        type Input = Under;
        type Prepared = ();

        fn prepare(&mut self, under: &Under, _: &mut RenderContext<'_, Xrgb8888>) {
            under.0.set(under.0.get() + 1);
        }

        fn render(&mut self, _: &(), cx: &mut RenderContext<'_, Xrgb8888>) {
            cx.for_each_span(|span| span.pixels.fill(Xrgb8888::from_rgb(255, 0, 0)));
        }
    }

    impl<B, S, D> Paint<Cover, f32> for Renderer<B, S, D>
    where
        B: PixelBuffer<Pixel = Xrgb8888>,
        S: RenderStrategy<B>,
        D: DamageTracker,
    {
        fn paint(&mut self, bounds: LogicalRect, cover: &Cover) {
            let mut cx = self.record(bounds);
            let area = cover.area;
            let opaque = cover.report.then_some(area);
            cx.push_render::<CoverRenderer>(cover.clone(), opaque);
        }
    }

    #[derive(Default)]
    struct CoverRenderer;

    impl Render<Xrgb8888> for CoverRenderer {
        type Input = Cover;
        type Prepared = Cover;

        fn prepare(&mut self, cover: &Cover, _: &mut RenderContext<'_, Xrgb8888>) -> Cover {
            cover.prepares.set(cover.prepares.get() + 1);
            cover.clone()
        }

        fn render(&mut self, cover: &Cover, cx: &mut RenderContext<'_, Xrgb8888>) {
            cx.for_each_span(|span| {
                let row = PhysicalRect::new(span.x, span.y, span.pixels.len() as i32, 1);
                if let Some(area) = row.intersection(cover.area) {
                    let color =
                        PremultipliedRgbaColor::new(Color::rgb(cover.value, cover.value, cover.value), span.coverage);
                    let start = (area.x - span.x) as usize;
                    for pixel in &mut span.pixels[start..start + area.width as usize] {
                        pixel.blend(color);
                    }
                }
            });
        }
    }

    fn check<D: DamageTracker>(make_damage: fn() -> D) {
        for mode in 0..4 {
            let mut renderer = new_renderer(VecBuffer::<Xrgb8888>::new(64, 24), renderer_config())
                .strategy(Scanline::default())
                .damage_tracker(make_damage());
            let mut reference = new_renderer(VecBuffer::<Xrgb8888>::new(64, 24), renderer_config());
            let under = Rc::new(Cell::new(0));
            let cover = Rc::new(Cell::new(0));
            let area = PhysicalRect::new(8, 4, 40, 16);
            let screen = LogicalRect::new(0.0, 0.0, 64.0, 24.0);
            for (frame, value) in [64, 128, 128].into_iter().enumerate() {
                under.set(0);
                cover.set(0);
                Rectangle::new().background(Color::BLACK).paint(screen, &mut renderer);
                Rectangle::new().background(Color::BLACK).paint(screen, &mut reference);
                renderer.paint(area.to_logical(SCALE), &Under(under.clone()));
                reference.paint(area.to_logical(SCALE), &Under(Rc::default()));
                let clip = match mode {
                    1 => Some((LogicalRect::new(16.0, 4.0, 24.0, 16.0), BorderRadius::default())),
                    2 => Some((area.to_logical(SCALE), BorderRadius::all(6.0))),
                    _ => None,
                };
                if let Some((area, radius)) = clip {
                    renderer.push_clip(area, radius);
                    reference.push_clip(area, radius);
                }
                let bounds = if mode == 3 {
                    LogicalRect::new(16.0, 4.0, 24.0, 16.0)
                } else {
                    screen
                };
                let command = Cover {
                    area,
                    value,
                    report: true,
                    prepares: cover.clone(),
                };
                reference.paint(
                    bounds,
                    &Cover {
                        report: false,
                        prepares: Rc::default(),
                        ..command.clone()
                    },
                );
                renderer.paint(bounds, &command);
                if clip.is_some() {
                    renderer.pop_clip();
                    reference.pop_clip();
                }
                renderer.render(1);
                reference.render(0);
                assert_eq!(renderer.buffer().pixels(), reference.buffer().pixels());
                if mode == 0 || frame == 2 {
                    assert_eq!(under.get(), 0);
                } else if frame == 0 {
                    assert_eq!(under.get(), 1);
                }
                assert_eq!(cover.get(), usize::from(frame != 2));
            }
        }
    }

    check(|| TileDamage::new(8));
    check(blit_gui::damage::command::CommandDiff::default);
    assert_eq!(size_of::<render::ErasedCommand<Xrgb8888>>(), 40);
    assert_eq!(size_of::<strategy::command::Metadata>(), 32);
}

#[test]
fn prepared_draws_capture_data_and_drop_results_once() {
    use alloc::rc::Rc;
    use core::cell::Cell;

    use blit::FrameSlice;

    #[derive(Default)]
    struct Counts {
        prepares: Cell<usize>,
        drops: Cell<usize>,
    }

    struct Prepared([u8; 1024], Rc<Counts>);

    impl Drop for Prepared {
        fn drop(&mut self) {
            self.1.drops.set(self.1.drops.get() + 1);
        }
    }

    struct Samples<'a>(&'a [u8], Rc<Counts>);

    struct SamplesData(FrameSlice<u8>, Rc<Counts>);

    impl Compare for SamplesData {
        fn equal(a: &Self, left: &DisplayList, b: &Self, right: &DisplayList) -> bool {
            left.store().view(a.0) == right.store().view(b.0)
        }
        fn hash(input: &Self, list: &DisplayList, state: &mut impl Hasher) {
            list.store().view(input.0).hash(state);
        }
    }

    impl<B, S, D> Paint<Samples<'_>, f32> for Renderer<B, S, D>
    where
        B: PixelBuffer<Pixel = Xrgb8888>,
        S: RenderStrategy<B>,
        D: DamageTracker,
    {
        fn paint(&mut self, bounds: LogicalRect, samples: &Samples<'_>) {
            let mut cx = self.record(bounds);
            let values = cx.store_mut().slice_from(samples.0);
            cx.push_render::<SamplesRenderer>(SamplesData(values, samples.1.clone()), None);
        }
    }

    #[derive(Default)]
    struct SamplesRenderer;

    impl Render<Xrgb8888> for SamplesRenderer {
        type Input = SamplesData;
        type Prepared = Prepared;

        fn prepare(
            &mut self,
            SamplesData(values, counts): &SamplesData,
            cx: &mut RenderContext<'_, Xrgb8888>,
        ) -> Prepared {
            counts.prepares.set(counts.prepares.get() + 1);
            Prepared([cx.store().view(*values)[0]; 1024], counts.clone())
        }

        fn render(&mut self, prepared: &Prepared, cx: &mut RenderContext<'_, Xrgb8888>) {
            let value = prepared.0[0];
            cx.for_each_span(|span| span.pixels.fill(Xrgb8888::from_rgb(value, value, value)));
        }
    }

    fn check<S: RenderStrategy<VecBuffer<Xrgb8888>>>(strategy: S) {
        let counts = Rc::<Counts>::default();
        let bounds = LogicalRect::new(0.0, 0.0, 64.0, 32.0);
        let mut renderer = new_renderer(VecBuffer::<Xrgb8888>::new(64, 32), renderer_config()).strategy(strategy);
        for (mode, expected) in [(0, 0), (1, 1), (2, 2), (3, 3), (3, 3)] {
            Rectangle::new().background(Color::BLACK).paint(bounds, &mut renderer);
            let mut values = [64];
            renderer.paint(bounds, &Samples(&values, counts.clone()));
            values.fill(128);
            assert_eq!(renderer.context.raster.prepared.used(), 0);
            Mesh {
                vertices: &[
                    MeshVertex::new(1.0, 1.0, Color::TRANSPARENT),
                    MeshVertex::new(3.0, 1.0, Color::TRANSPARENT),
                    MeshVertex::new(1.0, 3.0, Color::TRANSPARENT),
                ],
                indices: &[0, 1, 2],
            }
            .paint(bounds, &mut renderer);
            match mode {
                0 => {
                    for x in [0.0, 32.0] {
                        Rectangle::new()
                            .background(Color::WHITE)
                            .paint(LogicalRect::new(x, 0.0, 32.0, 32.0), &mut renderer);
                    }
                }
                1 => Rectangle::new()
                    .background(Color::WHITE)
                    .paint(LogicalRect::new(1.0, 0.0, 62.0, 32.0), &mut renderer),
                2 => Rectangle::new()
                    .background(Color::WHITE)
                    .opacity(0.5)
                    .paint(bounds, &mut renderer),
                _ => {}
            }
            renderer.render(1);
            assert_eq!(counts.prepares.get(), expected);
            assert_eq!(counts.drops.get(), expected);
            assert_eq!(Rc::strong_count(&counts), 1);
            for (index, pixel) in renderer.buffer().pixels().iter().enumerate() {
                let value = match mode {
                    0 => 255,
                    1 if (1..63).contains(&(index % 64)) => 255,
                    2 => 159,
                    _ => 64,
                };
                assert_eq!(*pixel, Xrgb8888::from_rgb(value, value, value));
            }
        }
    }
    check(Direct::default());
    check(Scanline::default());
    check(Scanline::default().span_occlusion(false));
}

#[test]
fn builtin_preparation_follows_damage_and_occlusion() {
    use alloc::rc::Rc;
    use core::cell::Cell;

    use crate::strategy::command::Payload;

    struct Check {
        scanline: Scanline,
        calls: Rc<Cell<usize>>,
    }

    impl RenderStrategy<VecBuffer<Xrgb8888>> for Check {
        fn render(&mut self, context: &mut RenderState<VecBuffer<Xrgb8888>>, damage: &impl DamageTracker) {
            assert_eq!(context.raster.len(), [4, 3, 2][self.calls.get()]);
            assert!(matches!(context.raster.get(1), Payload::Pending));
            if self.calls.get() < 2 {
                assert!(matches!(context.raster.get(2), Payload::Pending));
            }
            self.scanline.render(context, damage);
            if self.calls.get() == 0 {
                assert!(matches!(context.raster.get(1), Payload::Pending));
            } else {
                assert!(matches!(context.raster.get(1), Payload::Rectangle(_)));
            }
            if self.calls.get() < 2 {
                assert_eq!(matches!(context.raster.get(2), Payload::Pending), self.calls.get() == 0);
            }
            self.calls.set(self.calls.get() + 1);
        }
    }

    let calls = Rc::new(Cell::new(0));
    let mut renderer = new_renderer(VecBuffer::new(64, 24), renderer_config()).strategy(Check {
        scanline: Scanline::default(),
        calls: calls.clone(),
    });
    let bounds = LogicalRect::new(0.0, 0.0, 64.0, 24.0);
    let area = LogicalRect::new(1.0, 1.0, 30.0, 22.0);
    let unrelated = LogicalRect::new(33.0, 1.0, 30.0, 22.0);
    for (covered, color) in [
        (true, Color::WHITE),
        (false, Color::WHITE),
        (false, Color::BLACK),
        (false, Color::BLACK),
    ] {
        renderer.paint(bounds, &Clear);
        Rectangle::new().background(color).paint(area, &mut renderer);
        Rectangle::new()
            .background(Color::WHITE)
            .paint(unrelated, &mut renderer);
        if covered {
            Rectangle::new().background(Color::WHITE).paint(bounds, &mut renderer);
        }
        renderer.render(1);
    }
    assert_eq!(calls.get(), 3);
}

#[test]
fn shadow_masks_are_lazy_and_shared_until_frame_end() {
    struct Check(Scanline, usize);

    impl RenderStrategy<VecBuffer<Xrgb8888>> for Check {
        fn render(&mut self, context: &mut RenderState<VecBuffer<Xrgb8888>>, damage: &impl DamageTracker) {
            self.0.render(context, damage);
            assert_eq!(context.images.len(), self.1);
            self.1 += 1;
        }
    }

    let mut renderer = Renderer::new(VecBuffer::<Xrgb8888>::new(32, 20), text_system(), renderer_config())
        .register(render::shadow::Renderer::new(0))
        .strategy(Check(Scanline::default(), 0));
    let bounds = LogicalRect::new(0.0, 0.0, 32.0, 20.0);
    let shadow = Shadow::new(Color::WHITE).blur(2.0);
    for covered in [true, false] {
        Rectangle::new().background(Color::BLACK).paint(bounds, &mut renderer);
        renderer.paint(LogicalRect::new(8.0, 6.0, 8.0, 6.0), &shadow);
        renderer.paint(LogicalRect::new(18.0, 6.0, 8.0, 6.0), &shadow);
        assert!(renderer.context.images.is_empty());
        if covered {
            Rectangle::new().background(Color::WHITE).paint(bounds, &mut renderer);
        }
        renderer.render(1);
        assert!(renderer.context.images.is_empty());
    }
}

#[test]
fn widgets_record_into_the_renderer_context() {
    use core::time::Duration;

    use blit::{LogicalSize, Tree, input::Input};
    use blit_gui::{rectangle::Rectangle, shadow::Shadow, text::Text};

    let mut renderer = Renderer::new(VecBuffer::<Xrgb8888>::new(64, 48), text_system(), renderer_config());
    let mut tree = Tree::new(LogicalSize::new(64.0, 48.0));
    for _ in 0..2 {
        tree.build(
            &mut renderer,
            Duration::ZERO,
            Input::None,
            |mut panel: blit::Ui<'_, _>| {
                panel.clip();
                panel.insert(Rectangle::new().background(Color::WHITE));
                panel.insert(Shadow::new(Color::BLACK).blur(4.0).inset(true));
                panel.insert(blit_gui::blur::BackdropBlur::new(2.0));
                panel.insert(Text::new("paint"));
            },
        );
        tree.layout(&mut renderer);
        tree.paint(&mut renderer, Renderer::push_clip, Renderer::pop_clip);
        renderer.render(1);
        assert!(renderer.context.list.commands().is_empty());
        assert_eq!(renderer.renderers.len(), 2);
        assert!(renderer.buffer().pixels().iter().any(|pixel| pixel.raw() != 0xffffff));
    }
}

#[test]
fn oversized_borders_fill_rectangle() {
    let area = LogicalRect::new(0.0, 0.0, 8.0, 8.0);
    let stops = [
        GradientStop::new(0.0, Color::WHITE),
        GradientStop::new(1.0, Color::WHITE),
    ];
    for border in [
        Border::new(f32::MAX, Color::WHITE),
        Border::new(f32::MAX, LinearGradient::new(&stops)),
    ] {
        let mut renderer = new_renderer(VecBuffer::<Xrgb8888>::new(8, 8), renderer_config());
        Rectangle::new().border(border).paint(area, &mut renderer);
        renderer.render(0);
        assert!(renderer.buffer().pixels().iter().all(|pixel| pixel.raw() == 0xffffff));
    }
}

#[test]
fn scattered_tiles_stay_local_across_command_reorders() {
    let mut renderer = new_renderer(
        TrackingBuffer {
            pixels: vec![Xrgb8888::default(); 643 * 53],
            lines: Vec::new(),
            ranges: Vec::new(),
            width: 643,
            height: 53,
        },
        RendererConfig {
            damage_tile_size: 8,
            ..renderer_config()
        },
    )
    .strategy(Scanline::default());
    for frame in 0..3 {
        renderer.buffer_mut().ranges.clear();

        renderer.paint((PhysicalRect::new(0, 0, 643, 53)).to_logical(SCALE), &Clear);
        renderer.push_clip(
            LogicalRect::new(0.0, 0.0, if frame == 2 { 635.0 } else { 643.0 }, 53.0),
            BorderRadius::default(),
        );
        for position in 0..40 {
            let index = if frame == 2 { 39 - position } else { position };
            let area = LogicalRect::new((index * 16 + 1) as f32, 1.0, 2.0, 2.0);
            Rectangle::new()
                .background(if frame == 0 { Color::WHITE } else { Color::BLACK })
                .paint(area, &mut renderer);
        }
        renderer.pop_clip();
        renderer.render(1);

        let touched: usize = renderer.buffer().ranges.iter().map(Range::len).sum();
        assert_eq!(touched, [643 * 53, 40 * 8 * 8, 0][frame]);
    }
}

#[test]
fn dirty_tiles_preserve_gaps_and_blend_once() {
    fn check<S: RenderStrategy<VecBuffer<Xrgb8888>> + Default>() {
        let screen = PhysicalRect::new(0, 0, 7, 5);
        let regions = [
            PhysicalRect::new(1, 0, 2, 2),
            PhysicalRect::new(3, 1, 1, 2),
            PhysicalRect::new(6, 4, 4, 4),
            PhysicalRect::new(-4, 4, 5, 1),
        ];
        let mut renderer = new_renderer(
            VecBuffer::<Xrgb8888>::new(7, 5),
            RendererConfig {
                damage_tile_size: 2,
                ..renderer_config()
            },
        )
        .strategy(S::default());
        for frame in 0..2 {
            Rectangle::new()
                .background(Color::rgba(255, 0, 0, 128))
                .paint(screen.to_logical(SCALE), &mut renderer);
            for region in regions {
                Rectangle::new()
                    .background(Color::WHITE)
                    .opacity(frame as f32)
                    .paint(region.to_logical(SCALE), &mut renderer);
            }
            if frame == 0 {
                // seed tracking without drawing to isolate partial rasterization
                renderer.damage.update(&renderer.context.list, screen, 1.0, 1);
                renderer.context.list.clear();
                renderer.context.raster.clear();
            } else {
                renderer.render(1);
            }
        }
        let red = 0x800000;
        let white = 0xffffff;
        let expected = [
            [red, white, white, red, 0, 0, 0],
            [red, white, white, white, 0, 0, 0],
            [0, 0, red, white, 0, 0, 0],
            [0, 0, red, red, 0, 0, 0],
            [white, red, 0, 0, 0, 0, white],
        ];
        for (index, pixel) in renderer.buffer().pixels().iter().enumerate() {
            assert_eq!(pixel.raw(), expected[index / 7][index % 7], "pixel {index}");
        }
    }
    check::<Direct>();
    check::<Scanline>();
}

#[test]
fn reused_buffers_receive_every_change_since_their_last_presentation() {
    fn check<const COUNT: usize, D: DamageTracker>(stale: bool, damage: D) {
        let renderer = new_renderer(
            VecBuffer::<Argb8888>::new(37, 21),
            RendererConfig {
                damage_tile_size: 8,
                ..renderer_config()
            },
        )
        .strategy(Scanline::default());
        let mut renderer = renderer.damage_tracker(damage);
        let mut buffers: [_; COUNT] = core::array::from_fn(|_| VecBuffer::<Argb8888>::new(37, 21));
        let mut presented = [None; COUNT];
        for frame in 0..270usize {
            let index = if !stale {
                frame % COUNT
            } else if frame == 0 || frame == 255 {
                0
            } else {
                1 + frame % (COUNT - 1)
            };
            let age = presented[index]
                .map(|last| u8::try_from(frame - last).unwrap_or(0))
                .unwrap_or(0);
            core::mem::swap(renderer.buffer_mut(), &mut buffers[index]);
            let left = frame.min(19) % 5 * 7;

            renderer.paint((PhysicalRect::new(0, 0, 37, 21)).to_logical(SCALE), &Clear);
            let area = LogicalRect::new(left as f32, 2.0, 6.0, 16.0);
            Rectangle::new().background(Color::WHITE).paint(area, &mut renderer);
            renderer.render(age);
            let mut expected = [Argb8888::default(); 37 * 21];
            for row in 2..18 {
                expected[row * 37 + left..row * 37 + left + 6].fill(Argb8888::from_raw(u32::MAX));
            }
            assert_eq!(
                renderer.buffer().pixels(),
                expected,
                "buffers {COUNT} stale {stale} frame {frame} age {age}"
            );

            core::mem::swap(renderer.buffer_mut(), &mut buffers[index]);
            presented[index] = Some(frame);
        }
    }
    check::<1, _>(false, TileDamage::new(8));
    check::<1, _>(false, blit_gui::damage::command::CommandDiff::default());
    check::<2, _>(false, TileDamage::new(8));
    check::<2, _>(false, blit_gui::damage::command::CommandDiff::default());
    check::<3, _>(false, TileDamage::new(8));
    check::<3, _>(false, blit_gui::damage::command::CommandDiff::default());
    check::<3, _>(true, TileDamage::new(8));
    check::<3, _>(true, blit_gui::damage::command::CommandDiff::default());
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct BgrPixel {
    blue: u8,
    green: u8,
    red: u8,
}

impl Pixel for BgrPixel {
    fn to_rgba(self) -> PremultipliedRgbaColor {
        PremultipliedRgbaColor {
            red: self.red,
            green: self.green,
            blue: self.blue,
            alpha: 255,
        }
    }

    fn blend_translucent(&mut self, color: PremultipliedRgbaColor) {
        let inverse = 255 - color.alpha as u16;
        self.red = (self.red as u16 * inverse / 255) as u8 + color.red;
        self.green = (self.green as u16 * inverse / 255) as u8 + color.green;
        self.blue = (self.blue as u16 * inverse / 255) as u8 + color.blue;
    }

    fn from_rgb(red: u8, green: u8, blue: u8) -> Self {
        Self { blue, green, red }
    }
}

struct TrackingBuffer {
    pixels: Vec<Xrgb8888>,
    lines: Vec<usize>,
    ranges: Vec<Range<usize>>,
    width: usize,
    height: usize,
}

impl PixelBuffer for TrackingBuffer {
    type Pixel = Xrgb8888;

    fn width(&self) -> usize {
        self.width
    }

    fn height(&self) -> usize {
        self.height
    }

    fn line_mut(&mut self, line: usize) -> &mut [Xrgb8888] {
        let start = line * self.width;
        &mut self.pixels[start..start + self.width]
    }

    fn write_line(&mut self, line: usize, range: Range<usize>) -> &mut [Xrgb8888] {
        self.lines.push(line);
        self.ranges.push(range.clone());
        let start = line * self.width;
        &mut self.pixels[start + range.start..start + range.end]
    }
}

fn renderer_config() -> RendererConfig {
    RendererConfig {
        damage_tile_size: 32,
        glyph_cache_capacity: 1024 * 1024,
    }
}

fn new_renderer<B: PixelBuffer>(buffer: B, config: RendererConfig) -> Renderer<B> {
    Renderer::new(buffer, text_system(), config)
}

fn text_system() -> Box<dyn TextSystem> {
    let mut fonts = FontContext {
        collection: Collection::new(CollectionOptions {
            shared: false,
            system_fonts: false,
        }),
        source_cache: SourceCache::default(),
    };
    let registered = fonts.collection.register_fonts(
        Blob::new(alloc::sync::Arc::new(include_bytes!(env!("BLIT_TEST_FONT")).as_slice())),
        None,
    );
    let name = alloc::string::String::from(fonts.collection.family_name(registered[0].0).unwrap());
    Box::new(blit_text_parley::Backend::new(fonts).font(FontId::default(), [FontFamilyName::Named(name.into())]))
}

#[test]
fn renderer_supports_custom_pixel_layouts() {
    let mut renderer = new_renderer(VecBuffer::<BgrPixel>::new(96, 24), renderer_config());
    let clip = renderer.screen();

    Rectangle::new()
        .background(Color::rgb(12, 34, 56))
        .paint(clip.to_logical(SCALE), &mut renderer);
    renderer.paint(clip.to_logical(SCALE), &blit_gui::blur::BackdropBlur::new(2.0));
    renderer.render(0);
    assert_eq!(
        renderer.buffer().pixels()[0],
        BgrPixel {
            blue: 56,
            green: 34,
            red: 12
        }
    );

    let text =
        renderer
            .context
            .text
            .system
            .rich_text("M M", &[Span::new(0..2), Span::new(2..3)], TextStyle::new().size(20.0));
    for (x, mut colors) in [
        (0.0, [Color::WHITE, Color::rgb(255, 0, 0)]),
        (32.0, [Color::rgb(255, 0, 0), Color::WHITE]),
    ] {
        let stored = renderer.store_mut().slice_from(&colors);
        renderer.paint(LogicalRect::new(x, 0.0, 32.0, 24.0), &FrameText::new(text, stored));
        colors.fill(Color::TRANSPARENT);
    }
    let stored = renderer.store_mut().slice_from(&[Color::WHITE]);
    renderer.paint(LogicalRect::new(64.0, 0.0, 32.0, 24.0), &FrameText::new(text, stored));
    renderer.render(0);

    let pixels = renderer.buffer().pixels();
    for (column, white) in [true, false, false, true, true, true].into_iter().enumerate() {
        assert!(pixels.chunks_exact(96).any(|row| {
            row[column * 16..(column + 1) * 16]
                .iter()
                .any(|pixel| pixel.red > 12 && (pixel.green > 34) == white)
        }));
    }
}

#[test]
fn meshes_preserve_interpolation_shared_edges_and_order() {
    fn check<S: RenderStrategy<VecBuffer<BgrPixel>> + Default>() {
        let mut renderer = new_renderer(VecBuffer::new(32, 16), renderer_config()).strategy(S::default());
        let mut reference = new_renderer(VecBuffer::new(32, 16), renderer_config()).strategy(S::default());
        let bounds = LogicalRect::new(0.0, 0.0, 32.0, 16.0);
        let red = Color::rgba(255, 0, 0, 128);
        let green = Color::rgba(0, 255, 0, 128);
        let vertices = [
            MeshVertex::new(0.0, 0.0, red),
            MeshVertex::new(8.0, 0.0, red),
            MeshVertex::new(0.0, 8.0, red),
            MeshVertex::new(8.0, 8.0, red),
            MeshVertex::new(8.0, 0.0, Color::rgb(255, 0, 0)),
            MeshVertex::new(16.0, 0.0, Color::rgb(0, 255, 0)),
            MeshVertex::new(8.0, 8.0, Color::rgb(0, 0, 255)),
            MeshVertex::new(16.0, 4.0, red),
            MeshVertex::new(32.0, 4.0, red),
            MeshVertex::new(24.0, 16.0, red),
            MeshVertex::new(16.0, 0.0, green),
            MeshVertex::new(32.0, 0.0, green),
            MeshVertex::new(24.0, 12.0, green),
            MeshVertex::new(0.0, 8.0, Color::rgba(255, 0, 0, 128)),
            MeshVertex::new(16.0, 8.0, Color::rgba(0, 255, 0, 96)),
            MeshVertex::new(0.0, 16.0, Color::rgba(0, 0, 255, 64)),
        ];
        for frame in [0, 1, 1, 0] {
            let mut indices = [0, 1, 2, 2, 1, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
            if frame == 1 {
                indices[9..].rotate_left(3);
            }
            for split in [false, true] {
                let target = if split { &mut reference } else { &mut renderer };
                Rectangle::new().background(Color::BLACK).paint(bounds, target);
                target.push_clip(bounds, BorderRadius::all(frame as f32 * 2.0));
                for indices in [&indices[..9], &indices[9..]] {
                    for indices in indices.chunks(if split { 3 } else { indices.len() }) {
                        Mesh {
                            vertices: &vertices,
                            indices,
                        }
                        .paint(bounds, target);
                    }
                    let overlay = LogicalRect::new(20.0, 4.0, 4.0, 8.0);
                    Rectangle::new()
                        .background(Color::rgba(0, 0, 255, 96))
                        .paint(overlay, target);
                }
                target.pop_clip();
            }
            indices.fill(0);
            renderer.render(1);
            reference.render(0);
            let pixels = renderer.buffer().pixels();
            assert_eq!(pixels, reference.buffer().pixels());
            if frame == 0 {
                assert!(
                    pixels
                        .chunks_exact(32)
                        .take(8)
                        .all(|row| row[..8].iter().all(|pixel| *pixel
                            == BgrPixel {
                                red: 128,
                                green: 0,
                                blue: 0
                            }))
                );
                assert!(pixels[32 + 9].red > pixels[32 + 9].green);
                assert!(pixels[32 + 13].green > pixels[32 + 13].red);
                assert!(pixels[5 * 32 + 9].blue > pixels[5 * 32 + 9].red);
                assert_eq!(
                    pixels[9 * 32 + 1],
                    BgrPixel {
                        red: 92,
                        green: 9,
                        blue: 12
                    }
                );
            }
        }
    }

    check::<Direct>();
    check::<Scanline>();
}

#[test]
fn mesh_occlusion_uses_screen_and_ancestor_clip_bounds() {
    struct Check<S>(S, bool);

    impl<S: RenderStrategy<VecBuffer<Xrgb8888>>> RenderStrategy<VecBuffer<Xrgb8888>> for Check<S> {
        fn render(&mut self, context: &mut RenderState<VecBuffer<Xrgb8888>>, damage: &impl DamageTracker) {
            self.0.render(context, damage);
            assert_eq!(context.raster.meshes[0].triangles.len(), if self.1 { 0 } else { 2 });
        }
    }

    fn check<S: RenderStrategy<VecBuffer<Xrgb8888>>>(make: fn() -> S) {
        for scale in [1.0, 1.5] {
            for clipped in [false, true] {
                for (opacity, radius) in [(1.0, 0.0), (0.5, 0.0), (1.0, 2.0)] {
                    let hidden = opacity == 1.0 && radius == 0.0;
                    let mut renderer = new_renderer(
                        VecBuffer::new(24, 24),
                        RendererConfig {
                            damage_tile_size: 4,
                            ..renderer_config()
                        },
                    )
                    .strategy(Check(make(), hidden));
                    renderer.set_scale(scale);
                    let screen = renderer.screen().to_logical(Scale2::uniform(scale));
                    renderer.paint(screen, &Clear);
                    let cover = if clipped {
                        renderer.push_clip(LogicalRect::new(8.0, 8.0, 8.0, 8.0), BorderRadius::all(2.0));
                        renderer.push_clip(LogicalRect::new(4.0, 4.0, 16.0, 16.0), BorderRadius::default());
                        LogicalRect::new(8.0, 8.0, 8.0, 8.0)
                    } else {
                        screen
                    };
                    Mesh {
                        vertices: &[
                            MeshVertex::new(-16.0, -16.0, Color::WHITE),
                            MeshVertex::new(48.0, -16.0, Color::WHITE),
                            MeshVertex::new(-16.0, 48.0, Color::WHITE),
                            MeshVertex::new(48.0, 48.0, Color::WHITE),
                        ],
                        indices: &[0, 1, 2, 2, 1, 3],
                    }
                    .paint(LogicalRect::new(-16.0, -16.0, 64.0, 64.0), &mut renderer);
                    if clipped {
                        renderer.pop_clip();
                        renderer.pop_clip();
                    }
                    let marker = LogicalRect::new(0.0, 0.0, 1.0, 1.0);
                    Rectangle::new().background(Color::WHITE).paint(marker, &mut renderer);
                    Rectangle::new()
                        .background(Color::BLACK)
                        .opacity(opacity)
                        .radius(radius)
                        .paint(cover, &mut renderer);
                    renderer.render(0);
                }
            }
        }
    }
    check(Direct::default);
    check(Scanline::default);
    check(|| Scanline::default().span_occlusion(false));
}

#[test]
fn recorded_commands_track_damage_and_invalidation() {
    let mut renderer = new_renderer(
        TrackingBuffer {
            pixels: vec![Xrgb8888::default(); 16],
            lines: Vec::new(),
            ranges: Vec::new(),
            width: 4,
            height: 4,
        },
        renderer_config(),
    )
    .strategy(Scanline::default());
    let rectangle_area = LogicalRect::new(0.0, 0.0, 2.0, 2.0);
    let rectangle = Rectangle::new().background(Color::WHITE);
    let render = |renderer: &mut Renderer<TrackingBuffer, Scanline>| {
        renderer.buffer_mut().lines.clear();
        rectangle.paint(rectangle_area, renderer);
        renderer.render(1);
    };

    render(&mut renderer);
    assert!(!renderer.buffer().lines.is_empty());

    render(&mut renderer);
    assert!(renderer.buffer().lines.is_empty());

    renderer.invalidate_all();
    render(&mut renderer);
    assert!(!renderer.buffer().lines.is_empty());

    renderer.set_scale(2.0);
    render(&mut renderer);
    assert!(!renderer.buffer().lines.is_empty());

    let buffer = renderer.buffer_mut();
    buffer.width = 8;
    buffer.pixels.resize(8 * 4, Xrgb8888::default());
    render(&mut renderer);
    assert!(!renderer.buffer().lines.is_empty());
}

#[test]
fn paint_changes_invalidate_damage_without_changing_bounds() {
    fn check<D: DamageTracker>(damage: impl Fn() -> D) {
        let area = LogicalRect::new(0.0, 0.0, 16.0, 16.0);
        for case in ["fill", "border", "conic", "text", "image", "shadow", "mesh", "clip"] {
            let mut renderer = new_renderer(
                TrackingBuffer {
                    pixels: vec![Xrgb8888::default(); 16 * 16],
                    lines: Vec::new(),
                    ranges: Vec::new(),
                    width: 16,
                    height: 16,
                },
                renderer_config(),
            )
            .strategy(Scanline::default())
            .damage_tracker(damage());
            let image = renderer.create_image(ImageData::new(
                ImagePixels::Static(&[255, 255, 255]),
                ImageFormat::Rgb8,
                1,
                1,
            ));
            let text = renderer.text().text_run("M", TextStyle::default());
            for (frame, color) in [Color::BLACK, Color::WHITE, Color::WHITE].into_iter().enumerate() {
                renderer.buffer_mut().ranges.clear();
                renderer.paint(area, &Clear);
                match case {
                    "fill" | "border" => {
                        let stops = [GradientStop::new(0.0, Color::BLACK), GradientStop::new(1.0, color)];
                        let gradient = LinearGradient::new(&stops);
                        let rectangle = if case == "fill" {
                            Rectangle::new().background(gradient)
                        } else {
                            Rectangle::new().border(Border::new(2.0, gradient))
                        };
                        rectangle.paint(area, &mut renderer);
                    }
                    "conic" => {
                        let stops = [
                            GradientStop::new(0.0, Color::BLACK),
                            GradientStop::new(1.0, Color::WHITE),
                        ];
                        Rectangle::new()
                            .background(ConicGradient::new(&stops).angle(if frame == 0 { 0.0 } else { 90.0 }))
                            .paint(area, &mut renderer);
                    }
                    "text" => {
                        let colors = renderer.store_mut().slice_from(&[color]);
                        renderer.paint(area, &FrameText::new(text, colors));
                    }
                    "image" => renderer.paint(area, &Image::new(&image).opacity(if frame == 0 { 0.5 } else { 1.0 })),
                    "shadow" => renderer.paint(area, &Shadow::new(color).blur(2.0).inset(true)),
                    "mesh" => Mesh {
                        vertices: &[
                            MeshVertex::new(0.0, 0.0, color),
                            MeshVertex::new(16.0, 0.0, Color::WHITE),
                            MeshVertex::new(0.0, 16.0, Color::WHITE),
                        ],
                        indices: &[0, 1, 2],
                    }
                    .paint(area, &mut renderer),
                    "clip" => {
                        renderer.push_clip(area, BorderRadius::all(if frame == 0 { 0.0 } else { 4.0 }));
                        Rectangle::new().background(Color::WHITE).paint(area, &mut renderer);
                        renderer.pop_clip();
                    }
                    _ => unreachable!(),
                }
                renderer.render(1);
                assert_eq!(renderer.buffer().ranges.is_empty(), frame == 2, "{case} frame {frame}");
            }
        }
    }
    check(|| TileDamage::new(8));
    check(blit_gui::damage::command::CommandDiff::default);
}

#[test]
fn text_placement_tracks_physical_clip_size() {
    let config = renderer_config();
    let mut renderer = new_renderer(VecBuffer::<Xrgb8888>::new(16, 24), config);
    for (x, y) in [(0.0, 0.0), (0.5, 0.0), (0.0, 0.5)] {
        let mut fresh = new_renderer(VecBuffer::<Xrgb8888>::new(16, 24), config);
        for renderer in [&mut renderer, &mut fresh] {
            let text =
                renderer
                    .text()
                    .rich_text("MM", &[Span::new(0..1), Span::new(1..2)], TextStyle::new().size(20.0));
            let screen = renderer.screen();
            renderer.paint(screen.to_logical(SCALE), &Clear);
            let colors = renderer.store_mut().slice_from(&[Color::rgb(255, 0, 0), Color::WHITE]);
            renderer.paint(
                LogicalRect::new(x, y, 8.0, 8.0),
                &FrameText::new(text, colors).offset(blit::LogicalPoint::new(12.0, 0.0)),
            );
            renderer.render(0);
        }
        assert_eq!(renderer.buffer().pixels(), fresh.buffer().pixels());
        assert!(fresh.buffer().pixels().iter().any(|pixel| pixel.raw() & 0xff00 != 0));
    }
}

#[test]
fn clear_resets_stale_pixels_before_drawing() {
    fn render<S: RenderStrategy<VecBuffer<Argb8888>>>(strategy: S, clear: bool, stale: Argb8888) -> Vec<Argb8888> {
        let mut renderer = new_renderer(VecBuffer::<Argb8888>::new(12, 10), renderer_config()).strategy(strategy);
        renderer.buffer_mut().pixels_mut().fill(stale);
        let screen = renderer.screen();
        let rectangle_area = LogicalRect {
            width: 12.0,
            height: 10.0,
            ..LogicalRect::default()
        };
        let rectangle = Rectangle::new()
            .background(Color::rgba(40, 120, 220, 144))
            .border(Border::new(2.0, Color::rgba(240, 80, 30, 192)))
            .radius(5.0);

        if clear {
            renderer.paint(screen.to_logical(SCALE), &Clear);
        }
        rectangle.paint(rectangle_area, &mut renderer);
        renderer.render(0);
        renderer.buffer().pixels().to_vec()
    }

    let transparent = Argb8888::default();
    let stale = Argb8888::from_raw(0xff32_6496);
    let expected = render(Direct::default(), false, transparent);
    let direct = render(Direct::default(), true, stale);
    let scanline = render(Scanline::default(), true, stale);

    assert_eq!(direct, expected);
    assert_eq!(scanline, expected);
    assert_eq!(expected[0], transparent);
    assert_ne!(expected[12 / 2 + 10 / 2 * 12], transparent);

    let mut renderer = new_renderer(VecBuffer::<Argb8888>::new(12, 10), renderer_config());
    renderer.buffer_mut().pixels_mut().fill(stale);
    let screen = renderer.screen();

    renderer.paint(screen.to_logical(SCALE), &Clear);
    renderer.render(0);
    assert!(renderer.buffer().pixels().iter().all(|pixel| *pixel == transparent));
}

#[test]
fn images_keep_native_size_and_ownership_until_last_reference() {
    use core::time::Duration;

    use blit::{Constraints, Size, Tree, input::Input};

    let mut renderer = new_renderer(VecBuffer::<Xrgb8888>::new(8, 4), renderer_config());
    let texture = ImageData::new(ImagePixels::Static(&[255; 8 * 4 * 4]), ImageFormat::Rgba8, 8, 4);

    let first = renderer.create_image(texture);
    let retained = Image::new(&first).fit(ImageFit::Contain);
    let first_id = first.id();
    renderer.render(0);
    drop(first);
    let mut tree = Tree::new(Size::new(8.0, 4.0));
    for (maximum, expected) in [
        (Size::new(8.0, 4.0), Size::new(8.0, 4.0)),
        (Size::new(4.0, 4.0), Size::new(4.0, 2.0)),
        (Size::new(8.0, 4.0), Size::new(8.0, 4.0)),
    ] {
        tree.build(&mut renderer, Duration::ZERO, Input::None, |ui: blit::Ui<'_, _>| {
            let mut root = ui.layout(());
            let mut child = root.child().ui();
            let node = child.id();
            child.insert(retained.clone());
            drop(child);
            assert_eq!(root.layout_child(node, Constraints::loose(maximum)), expected);
        });
        tree.layout(&mut renderer);
        let screen = renderer.screen().to_logical(SCALE);
        renderer.paint(screen, &Clear);
        tree.paint(&mut renderer, Renderer::push_clip, Renderer::pop_clip);
        renderer.render(1);
        assert_eq!(renderer.buffer().pixels()[0], Xrgb8888::from_rgb(255, 255, 255));
        assert!(renderer.context.images.get(first_id.try_into().unwrap()).is_some());
    }

    drop(retained);
    renderer.render(0);
    assert!(renderer.context.images.get(first_id.try_into().unwrap()).is_none());

    let replacement = renderer.create_image(ImageData::new(
        ImagePixels::Static(&[0, 255, 0, 255]),
        ImageFormat::Rgba8,
        1,
        1,
    ));
    assert_ne!(replacement.id(), first_id);
    assert_eq!(replacement.id() as u32, first_id as u32);
}

#[test]
fn image_alpha_rows_are_cached_and_used() {
    use core::sync::atomic::{AtomicUsize, Ordering};

    static BLENDED: AtomicUsize = AtomicUsize::new(0);
    static COPIED: AtomicUsize = AtomicUsize::new(0);

    #[derive(Clone, Copy)]
    struct TrackingPixel;

    impl Pixel for TrackingPixel {
        fn to_rgba(self) -> PremultipliedRgbaColor {
            PremultipliedRgbaColor::default()
        }

        fn blend_translucent(&mut self, _color: PremultipliedRgbaColor) {
            unreachable!()
        }

        fn from_rgb(_red: u8, _green: u8, _blue: u8) -> Self {
            Self
        }

        fn blend_texture_slice_rgba(pixels: &mut [Self], source: &[PremultipliedRgbaColor], _opacity: u8) {
            BLENDED.fetch_add(pixels.len().min(source.len()), Ordering::Relaxed);
        }

        fn copy_texture_slice_rgba(pixels: &mut [Self], source: &[PremultipliedRgbaColor]) {
            COPIED.fetch_add(pixels.len().min(source.len()), Ordering::Relaxed);
        }

        fn blend_texture_slice_alpha(pixels: &mut [Self], _color: Color, alpha: &[u8]) {
            BLENDED.fetch_add(pixels.len().min(alpha.len()), Ordering::Relaxed);
        }
    }

    let alpha = [
        0, 255, 255, 255, 0, 0, 0, 255, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 255, 255, 0, 0, 255, 255,
    ];
    let mut pixels = [0; 6 * 4 * 4];
    for (pixel, alpha) in pixels.chunks_exact_mut(4).zip(alpha) {
        pixel.copy_from_slice(&[alpha / 2, alpha / 4, alpha / 8, alpha]);
    }
    let mut renderer =
        new_renderer(VecBuffer::<TrackingPixel>::new(6, 4), renderer_config()).strategy(Scanline::default());
    let image = renderer.create_image(ImageData::new(
        ImagePixels::Owned(pixels.into()),
        ImageFormat::Rgba8Premultiplied,
        6,
        4,
    ));
    renderer.render(0);
    let key = image.id();
    let rows = &renderer.context.images.get(key.try_into().unwrap()).unwrap().alpha_rows;
    let rows: [_; 4] = core::array::from_fn(|index| rows.get(ImageFormat::Rgba8Premultiplied, index).unwrap());
    assert!(rows.iter().map(|row| row.visible_start).eq([1, 1, 0, 0]));
    assert!(rows.iter().map(|row| row.visible_end).eq([4, 4, 6, 6]));
    assert!(rows.iter().map(|row| row.opaque_start).eq([1, 1, 0, 0]));
    assert!(rows.iter().map(|row| row.opaque_end).eq([4, 4, 2, 2]));
    assert!(
        renderer
            .context
            .images
            .get(key.try_into().unwrap())
            .unwrap()
            .has_opaque_spans
    );
    assert!(!renderer.context.images.get(key.try_into().unwrap()).unwrap().opaque);

    let screen = renderer.screen();
    let request = Image::new(&image);
    BLENDED.store(0, Ordering::Relaxed);
    COPIED.store(0, Ordering::Relaxed);

    renderer.paint(screen.to_logical(SCALE), &request);
    renderer.render(0);
    assert_eq!(COPIED.load(Ordering::Relaxed), 10);
    assert_eq!(BLENDED.load(Ordering::Relaxed), 8);

    BLENDED.store(0, Ordering::Relaxed);
    COPIED.store(0, Ordering::Relaxed);

    renderer.paint(screen.to_logical(SCALE), &request.opacity(0.5));
    renderer.render(0);
    assert_eq!(COPIED.load(Ordering::Relaxed), 0);
    assert_eq!(BLENDED.load(Ordering::Relaxed), 18);

    let image = renderer.create_image(ImageData::new(
        ImagePixels::Owned(
            [
                0, 64, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 2, 0, 0, 255, 255, 255, 255, 255, 255,
            ]
            .into(),
        ),
        ImageFormat::Alpha8(Color::WHITE),
        6,
        4,
    ));
    renderer.render(0);
    let key = image.id();
    let rows = &renderer.context.images.get(key.try_into().unwrap()).unwrap().alpha_rows;
    let rows: [_; 4] = core::array::from_fn(|index| rows.get(ImageFormat::Alpha8(Color::WHITE), index).unwrap());
    assert!(rows.iter().map(|row| row.visible_start).eq([1, 0, 1, 0]));
    assert!(rows.iter().map(|row| row.visible_end).eq([3, 0, 4, 6]));
    assert!(rows.iter().all(|row| row.opaque_start == 0 && row.opaque_end == 0));
    BLENDED.store(0, Ordering::Relaxed);

    renderer.paint(screen.to_logical(SCALE), &Image::new(&image));
    renderer.render(0);
    assert_eq!(BLENDED.load(Ordering::Relaxed), 11);

    let image = renderer.create_image(ImageData::new(
        ImagePixels::Static(&[255; 6 * 4]),
        ImageFormat::Alpha8(Color::WHITE),
        6,
        4,
    ));
    renderer.render(0);
    let key = image.id();
    let image = &renderer.context.images.get(key.try_into().unwrap()).unwrap();
    assert!(image.opaque);
    assert!(image.alpha_rows.get(ImageFormat::Alpha8(Color::WHITE), 0).is_none());

    let image = renderer.create_image(ImageData::new(
        ImagePixels::Static(&[255; 6 * 4 * 4]),
        ImageFormat::Rgba8Premultiplied,
        6,
        4,
    ));
    renderer.render(0);
    let key = image.id();
    let image = &renderer.context.images.get(key.try_into().unwrap()).unwrap();
    assert!(image.opaque);
    assert!(image.alpha_rows.get(ImageFormat::Rgba8Premultiplied, 0).is_none());
}

#[test]
fn scanline_skips_commands_behind_opaque_content() {
    static RECTANGLE_PIXELS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

    #[derive(Clone, Copy, Default)]
    struct CountingPixel {
        color: Xrgb8888,
        draws: u8,
    }

    impl Pixel for CountingPixel {
        fn to_rgba(self) -> PremultipliedRgbaColor {
            self.color.to_rgba()
        }

        fn blend_translucent(&mut self, color: PremultipliedRgbaColor) {
            self.color.blend(color);
            self.draws += 1;
        }

        fn from_rgb(red: u8, green: u8, blue: u8) -> Self {
            Self {
                color: Xrgb8888::from_rgb(red, green, blue),
                draws: 0,
            }
        }

        fn blend_slice(pixels: &mut [Self], color: PremultipliedRgbaColor) {
            if color.alpha != 0 {
                RECTANGLE_PIXELS.fetch_add(pixels.len(), core::sync::atomic::Ordering::Relaxed);
            }
            match color.alpha {
                0 => {}
                255 => pixels.iter_mut().for_each(|pixel| {
                    pixel.color = Xrgb8888::from_rgb(color.red, color.green, color.blue);
                    pixel.draws += 1;
                }),
                _ => pixels.iter_mut().for_each(|pixel| pixel.blend(color)),
            }
        }
    }

    let mut renderer =
        new_renderer(VecBuffer::<CountingPixel>::new(4, 2), renderer_config()).strategy(Scanline::default());
    let area = LogicalRect {
        width: 4.0,
        height: 2.0,
        ..LogicalRect::default()
    };

    Rectangle::new()
        .background(Color::rgba(255, 0, 0, 128))
        .paint(area, &mut renderer);
    Rectangle::new()
        .background(Color::rgb(0, 255, 0))
        .paint(area, &mut renderer);
    Rectangle::new()
        .background(Color::rgba(0, 0, 255, 128))
        .paint(area, &mut renderer);
    renderer.render(0);

    let mut expected = Xrgb8888::from_rgb(0, 255, 0);
    expected.blend(PremultipliedRgbaColor::new(Color::rgba(0, 0, 255, 128), 255));
    assert!(
        renderer
            .buffer()
            .pixels()
            .iter()
            .all(|pixel| pixel.draws == 2 && pixel.color == expected)
    );

    let mut renderer =
        new_renderer(VecBuffer::<CountingPixel>::new(8, 7), renderer_config()).strategy(Scanline::default());
    let area = LogicalRect {
        width: 8.0,
        height: 7.0,
        ..LogicalRect::default()
    };

    Rectangle::new()
        .background(Color::rgba(255, 0, 0, 128))
        .paint(area, &mut renderer);
    Rectangle::new()
        .background(Color::rgb(0, 255, 0))
        .radius(3.0)
        .paint(area, &mut renderer);
    Rectangle::new()
        .background(Color::rgba(0, 0, 255, 128))
        .paint(area, &mut renderer);
    renderer.render(0);

    assert!(
        renderer.buffer().pixels()[3 * 8..4 * 8]
            .iter()
            .all(|pixel| pixel.draws == 2)
    );

    static IMAGE_PIXEL: [u8; 4] = [0, 255, 0, 255];
    let mut renderer =
        new_renderer(VecBuffer::<CountingPixel>::new(4, 2), renderer_config()).strategy(Scanline::default());
    let image = renderer.create_image(ImageData::new(
        ImagePixels::Static(&IMAGE_PIXEL),
        ImageFormat::Rgba8,
        1,
        1,
    ));
    let area = LogicalRect {
        width: 4.0,
        height: 2.0,
        ..LogicalRect::default()
    };
    let image = Image::new(&image);
    RECTANGLE_PIXELS.store(0, core::sync::atomic::Ordering::Relaxed);

    Rectangle::new()
        .background(Color::rgba(255, 0, 0, 128))
        .paint(area, &mut renderer);
    renderer.paint(area, &image);
    Rectangle::new()
        .background(Color::rgba(0, 0, 255, 128))
        .paint(area, &mut renderer);
    renderer.render(0);

    assert_eq!(RECTANGLE_PIXELS.load(core::sync::atomic::Ordering::Relaxed), 8);

    static TRANSPARENT_IMAGE_PIXEL: [u8; 4] = [0, 255, 0, 254];
    let transparent_image = renderer.create_image(ImageData::new(
        ImagePixels::Static(&TRANSPARENT_IMAGE_PIXEL),
        ImageFormat::Rgba8,
        1,
        1,
    ));
    let transparent_image = Image::new(transparent_image);
    RECTANGLE_PIXELS.store(0, core::sync::atomic::Ordering::Relaxed);

    Rectangle::new()
        .background(Color::rgba(255, 0, 0, 128))
        .paint(area, &mut renderer);
    renderer.paint(area, &transparent_image);
    Rectangle::new()
        .background(Color::rgba(0, 0, 255, 128))
        .paint(area, &mut renderer);
    renderer.render(0);

    assert_eq!(RECTANGLE_PIXELS.load(core::sync::atomic::Ordering::Relaxed), 16);

    static PARTIAL_IMAGE_PIXELS: [u8; 24] = [
        0, 0, 0, 0, 0, 128, 0, 128, 0, 255, 0, 255, 0, 255, 0, 255, 0, 128, 0, 128, 0, 0, 0, 0,
    ];
    static UNDERLAY_ALPHA: [u8; 1] = [128];
    let mut renderer =
        new_renderer(VecBuffer::<CountingPixel>::new(6, 1), renderer_config()).strategy(Scanline::default());
    let partial_image = renderer.create_image(ImageData::new(
        ImagePixels::Static(&PARTIAL_IMAGE_PIXELS),
        ImageFormat::Rgba8Premultiplied,
        6,
        1,
    ));
    let screen = renderer.screen();
    let underlay = renderer.create_image(ImageData::new(
        ImagePixels::Static(&UNDERLAY_ALPHA),
        ImageFormat::Alpha8(Color::BLACK),
        1,
        1,
    ));
    let underlay = Image::new(&underlay);
    let partial_image = Image::new(&partial_image);
    let background = Rectangle::new().background(Color::rgba(255, 0, 0, 128));
    let overlay = Rectangle::new().background(Color::rgba(0, 0, 255, 128));
    RECTANGLE_PIXELS.store(0, core::sync::atomic::Ordering::Relaxed);

    background.paint(screen.to_logical(SCALE), &mut renderer);
    renderer.paint(screen.to_logical(SCALE), &underlay);
    renderer.paint(screen.to_logical(SCALE), &partial_image);
    overlay.paint(screen.to_logical(SCALE), &mut renderer);
    renderer.render(0);
    assert_eq!(RECTANGLE_PIXELS.load(core::sync::atomic::Ordering::Relaxed), 14);
    for (rendered, source) in renderer
        .buffer()
        .pixels()
        .iter()
        .zip(PARTIAL_IMAGE_PIXELS.chunks_exact(4))
    {
        let mut expected = Xrgb8888::default();
        expected.blend(PremultipliedRgbaColor::new(Color::rgba(255, 0, 0, 128), 255));
        expected.blend(PremultipliedRgbaColor::new(Color::BLACK, 128));
        expected.blend(PremultipliedRgbaColor {
            red: source[0],
            green: source[1],
            blue: source[2],
            alpha: source[3],
        });
        expected.blend(PremultipliedRgbaColor::new(Color::rgba(0, 0, 255, 128), 255));
        assert_eq!(rendered.color, expected);
    }

    RECTANGLE_PIXELS.store(0, core::sync::atomic::Ordering::Relaxed);

    background.paint(screen.to_logical(SCALE), &mut renderer);
    renderer.paint(screen.to_logical(SCALE), &underlay);
    renderer.paint(screen.to_logical(SCALE), &partial_image.clone().opacity(0.5));
    overlay.paint(screen.to_logical(SCALE), &mut renderer);
    renderer.render(0);
    assert_eq!(RECTANGLE_PIXELS.load(core::sync::atomic::Ordering::Relaxed), 18);

    RECTANGLE_PIXELS.store(0, core::sync::atomic::Ordering::Relaxed);

    background.paint(screen.to_logical(SCALE), &mut renderer);
    renderer.paint(screen.to_logical(SCALE), &partial_image);
    overlay.paint(screen.to_logical(SCALE), &mut renderer);
    renderer.render(0);
    assert_eq!(RECTANGLE_PIXELS.load(core::sync::atomic::Ordering::Relaxed), 10);

    for radius in [0.0, 2.0] {
        for alpha in [255, 254] {
            for opacity in [1.0, 0.5] {
                let mut renderer = new_renderer(VecBuffer::<CountingPixel>::new(256, 8), renderer_config())
                    .strategy(Scanline::default());
                let screen = renderer.screen().to_logical(SCALE);
                Rectangle::new()
                    .background(Color::rgb(255, 0, 0))
                    .paint(screen, &mut renderer);
                let area = LogicalRect::new(64.0, 2.0, 128.0, 4.0);
                let stops = [
                    GradientStop::new(0.0, Color::rgb(0, 255, 0)),
                    GradientStop::new(1.0, Color::rgba(0, 0, 255, alpha)),
                ];
                Rectangle::new()
                    .background(LinearGradient::new(&stops))
                    .opacity(opacity)
                    .radius(radius)
                    .paint(area, &mut renderer);
                RECTANGLE_PIXELS.store(0, core::sync::atomic::Ordering::Relaxed);
                renderer.render(0);
                let drawn = RECTANGLE_PIXELS.load(core::sync::atomic::Ordering::Relaxed);
                if alpha == 255 && opacity == 1.0 {
                    assert!(drawn < 2048);
                    if radius == 0.0 {
                        assert_eq!(drawn, 1536);
                    }
                } else {
                    assert_eq!(drawn, 2048);
                }
            }
        }
    }
}

#[test]
fn gradients_match_between_strategies_and_rounded_clips() {
    fn render<S: RenderStrategy<VecBuffer<Xrgb8888>>>(
        strategy: S,
        gradient_background: bool,
    ) -> Renderer<VecBuffer<Xrgb8888>, S> {
        let mut renderer = new_renderer(VecBuffer::<Xrgb8888>::new(48, 36), renderer_config()).strategy(strategy);

        renderer.push_clip(
            LogicalRect {
                x: 2.0,
                y: 2.0,
                width: 44.0,
                height: 32.0,
            },
            BorderRadius {
                top_left: 10.0,
                top_right: 10.0,
                bottom_right: 10.0,
                bottom_left: 10.0,
            },
        );
        {
            let stops = [
                GradientStop::new(0.0, Color::rgba(255, 32, 16, 220)),
                GradientStop::new(0.4, Color::rgba(40, 240, 80, 180)),
                GradientStop::new(1.0, Color::rgba(32, 64, 255, 240)),
            ];
            Rectangle::new()
                .background(if gradient_background {
                    Fill::LinearGradient(LinearGradient::new(&stops))
                } else {
                    Color::rgba(20, 24, 32, 210).into()
                })
                .border(Border::new(3.0, LinearGradient::new(&stops).angle(135.0)))
                .radius(9.0)
                .paint(LogicalRect::new(4.0, 3.0, 40.0, 30.0), &mut renderer);
            Rectangle::new()
                .background(ConicGradient::new(&stops).center([0.3, 0.65]).angle(-35.0))
                .border(Border::new(2.0, ConicGradient::new(&stops).angle(75.0)))
                .radius(3.0)
                .paint(LogicalRect::new(8.0, 8.0, 12.0, 12.0), &mut renderer);
            Rectangle::new()
                .background(LinearGradient::new(&[]))
                .paint(LogicalRect::new(0.0, 0.0, 48.0, 36.0), &mut renderer);
        }
        renderer.pop_clip();
        renderer.render(0);
        renderer
    }

    for gradient_background in [false, true] {
        let direct = render(Direct::default(), gradient_background);
        let scanline = render(Scanline::default(), gradient_background);
        assert_eq!(scanline.buffer().pixels(), direct.buffer().pixels());
        let coarse = render(Scanline::default().span_occlusion(false), gradient_background);
        assert_eq!(coarse.buffer().pixels(), direct.buffer().pixels());
        assert_eq!(
            direct.buffer().pixels()[18 * 48 + 24].raw(),
            if gradient_background { 0x001c_945a } else { 0x0010_131a }
        );
    }

    let stops = [
        GradientStop::new(0.0, Color::BLACK),
        GradientStop::new(1.0, Color::WHITE),
    ];
    let mut renderer = new_renderer(VecBuffer::<Xrgb8888>::new(9, 9), renderer_config());
    Rectangle::new()
        .background(ConicGradient::new(&stops).angle(450.0))
        .paint(LogicalRect::new(0.0, 0.0, 9.0, 9.0), &mut renderer);
    renderer.render(0);
    let pixels = renderer.buffer().pixels();
    assert_eq!(pixels[4 * 9 + 4].raw(), 0);
    assert_eq!(pixels[8 * 9 + 4].raw(), 0);
    assert_eq!(pixels[4 * 9 + 8].raw(), 0xbfbfbf);
}

#[test]
fn rounded_clips_match_between_strategies() {
    static PIXEL: [u8; 3] = [0, 255, 0];
    fn render<S: RenderStrategy<VecBuffer<Xrgb8888>>>(strategy: S) -> Renderer<VecBuffer<Xrgb8888>, S> {
        let mut renderer = new_renderer(VecBuffer::<Xrgb8888>::new(16, 16), renderer_config()).strategy(strategy);
        let image = renderer.create_image(ImageData::new(ImagePixels::Static(&PIXEL), ImageFormat::Rgb8, 1, 1));
        let string = renderer.text().text_run("M", TextStyle::new());
        let screen = renderer.screen();
        let area = LogicalRect {
            width: 16.0,
            height: 16.0,
            ..LogicalRect::default()
        };
        let red = Rectangle::new().background(Color::rgb(255, 0, 0));
        let image = Image::new(&image);
        let colors = renderer.store_mut().slice_from(&[Color::WHITE]);
        let text = FrameText::new(string, colors);

        renderer.push_clip(
            area,
            BorderRadius {
                top_left: 8.0,
                top_right: 8.0,
                bottom_right: 8.0,
                bottom_left: 8.0,
            },
        );
        red.paint(screen.to_logical(SCALE), &mut renderer);
        renderer.push_clip(
            LogicalRect {
                width: 8.0,
                height: 8.0,
                ..area
            },
            BorderRadius::default(),
        );
        renderer.paint(screen.to_logical(SCALE), &image);
        renderer.paint(screen.to_logical(SCALE), &text);
        renderer.pop_clip();
        renderer.pop_clip();
        Rectangle::new()
            .background(Color::rgb(0, 0, 255))
            .paint(LogicalRect::new(15.0, 15.0, 1.0, 1.0), &mut renderer);
        renderer.render(0);
        renderer
    }

    let direct = render(Direct::default());
    let scanline = render(Scanline::default());

    assert_eq!(scanline.buffer().pixels(), direct.buffer().pixels());
    let coarse = render(Scanline::default().span_occlusion(false));
    assert_eq!(coarse.buffer().pixels(), direct.buffer().pixels());
    assert_eq!(direct.buffer().pixels()[0].raw(), 0);
    let edge = direct.buffer().pixels()[6].raw();
    assert!((1..255).contains(&((edge >> 8) & 0xff)));
    let edge = direct.buffer().pixels()[9].raw();
    assert!((1..255).contains(&((edge >> 16) & 0xff)));
    assert_eq!(direct.buffer().pixels()[15 * 16 + 15].raw(), 0x0000_00ff);
}

#[test]
fn dropped_image_remains_valid_until_frame_end() {
    static PIXEL: [u8; 4] = [255, 0, 0, 255];
    let mut renderer = new_renderer(VecBuffer::<Xrgb8888>::new(1, 1), renderer_config()).strategy(Scanline::default());
    let image = renderer.create_image(ImageData::new(ImagePixels::Static(&PIXEL), ImageFormat::Rgba8, 1, 1));
    let screen = renderer.screen();

    renderer.paint(screen.to_logical(SCALE), &Clear);
    renderer.paint(screen.to_logical(SCALE), &Image::new(&image));
    let image_id = image.id();
    drop(image);
    renderer.render(0);

    assert_eq!(renderer.buffer().pixels()[0].raw(), 0x00ff_0000);
    assert!(renderer.context.images.get(image_id.try_into().unwrap()).is_none());
    assert!(renderer.context.images.is_empty());

    let replacement = renderer.create_image(ImageData::new(
        ImagePixels::Static(&[0, 255, 0, 255]),
        ImageFormat::Rgba8,
        1,
        1,
    ));
    assert_ne!(replacement.id(), image_id);
    renderer.paint(screen.to_logical(SCALE), &Clear);
    renderer.render(0);
    assert_eq!(renderer.buffer().pixels()[0].raw(), 0);
}

#[test]
fn damage_trackers_preserve_overlapping_reorders() {
    fn check<D: DamageTracker>(make_damage: impl Fn() -> D) {
        let incremental =
            new_renderer(VecBuffer::<Xrgb8888>::new(16, 16), renderer_config()).strategy(Scanline::default());
        let mut incremental = incremental.damage_tracker(make_damage());
        let reference =
            new_renderer(VecBuffer::<Xrgb8888>::new(16, 16), renderer_config()).strategy(Scanline::default());
        let mut reference = reference.damage_tracker(make_damage());
        let frames: &[&[u8]] = &[
            &[0, 1, 2],
            &[0, 3, 1, 2, 4],
            &[0, 1, 2],
            &[2, 1, 0],
            &[2, 2, 1, 0],
            &[3, 4, 3, 4, 3, 4, 3, 4, 3, 4, 3, 4, 2, 1, 0],
            &[],
            &[0, 1, 2],
        ];
        for frame in frames {
            reference.invalidate_all();
            for renderer in [&mut incremental, &mut reference] {
                renderer.paint((PhysicalRect::new(0, 0, 16, 16)).to_logical(SCALE), &Clear);
                for &index in *frame {
                    let rectangle_area = LogicalRect::new(index as f32, index as f32, 10.0, 10.0);
                    let rectangle = Rectangle::new().background(Color::rgba(index * 50, 100, 200, 128));
                    rectangle.paint(rectangle_area, renderer);
                }
                renderer.render(1);
            }
            assert_eq!(incremental.buffer().pixels(), reference.buffer().pixels(), "{frame:?}");
        }
    }
    check(|| TileDamage::new(8));
    check(blit_gui::damage::command::CommandDiff::default);
}

#[test]
fn paths_antialias_edges_and_follow_fill_rules() {
    fn check<S: RenderStrategy<VecBuffer<BgrPixel>> + Default>() -> Vec<BgrPixel> {
        let mut renderer = new_renderer(VecBuffer::new(16, 16), renderer_config()).strategy(S::default());
        let white = Color::rgb(255, 255, 255);
        Rectangle::new()
            .background(Color::BLACK)
            .paint(LogicalRect::new(0.0, 0.0, 16.0, 16.0), &mut renderer);
        let mut builder = PathBuilder::new();
        builder
            .rect(LogicalRect::new(2.0, 2.0, 4.0, 4.0))
            .rect(LogicalRect::new(8.5, 2.0, 4.0, 4.0));
        builder.path().fill(white).paint(&mut renderer);
        for (x, rule) in [(0.0, FillRule::NonZero), (8.0, FillRule::EvenOdd)] {
            builder.clear();
            builder
                .rect(LogicalRect::new(x, 8.0, 8.0, 8.0))
                .rect(LogicalRect::new(x + 2.0, 10.0, 4.0, 4.0));
            builder.path().fill(white).rule(rule).paint(&mut renderer);
        }
        renderer.render(0);
        let pixels = renderer.buffer().pixels().to_vec();
        let at = |x: usize, y: usize| pixels[y * 16 + x].red;
        assert_eq!([at(1, 3), at(2, 3), at(5, 5), at(6, 5)], [0, 255, 255, 0]);
        assert!((120..=135).contains(&at(8, 3)) && (120..=135).contains(&at(12, 3)));
        assert_eq!(at(9, 3), 255);
        assert_eq!([at(1, 9), at(3, 11), at(9, 9), at(11, 11)], [255, 255, 255, 0]);
        pixels
    }
    assert_eq!(check::<Direct>(), check::<Scanline>());
}

#[test]
fn dirty_paths_match_full_redraws() {
    fn check<S: RenderStrategy<VecBuffer<BgrPixel>> + Default>() {
        let mut dirty = new_renderer(VecBuffer::new(96, 64), renderer_config())
            .strategy(S::default())
            .damage_tracker(blit_gui::damage::command::CommandDiff::default());
        let mut full = new_renderer(VecBuffer::new(96, 64), renderer_config())
            .strategy(S::default())
            .damage_tracker(blit_gui::damage::command::CommandDiff::default());
        let mut builder = PathBuilder::new();
        builder
            .move_to(-5.0, 4.25)
            .line_to(100.0, 1.5)
            .line_to(86.5, 69.0)
            .line_to(3.25, 62.0)
            .close();
        builder.rect(LogicalRect::new(28.5, 20.25, 30.0, 24.0));
        let stops = [
            GradientStop::new(0.0, Color::rgb(210, 30, 80)),
            GradientStop::new(1.0, Color::rgb(20, 160, 220)),
        ];
        for rule in [FillRule::NonZero, FillRule::EvenOdd] {
            for frame in 0..4 {
                for renderer in [&mut dirty, &mut full] {
                    Rectangle::new()
                        .background(Color::BLACK)
                        .paint(LogicalRect::new(0.0, 0.0, 96.0, 64.0), renderer);
                    builder
                        .path()
                        .fill(LinearGradient::new(&stops).angle(35.0))
                        .rule(rule)
                        .paint(renderer);
                    for area in [
                        LogicalRect::new(17.0, 11.0, 14.0, 9.0),
                        LogicalRect::new(65.0, 38.0, 10.0, 12.0),
                    ] {
                        Rectangle::new()
                            .background(Color::rgba(80 + frame * 30, 90, 90, 128))
                            .radius(3.0)
                            .paint(area, renderer);
                    }
                }
                dirty.render(if frame == 0 { 0 } else { 1 });
                full.render(0);
                assert_eq!(dirty.buffer().pixels(), full.buffer().pixels());
            }
        }
    }
    check::<Direct>();
    check::<Scanline>();
}

#[test]
fn path_strokes_match_rectangles_and_keep_gradient_coordinates() {
    fn check<S: RenderStrategy<VecBuffer<BgrPixel>> + Default>() {
        let stops = [
            GradientStop::new(0.0, Color::BLACK),
            GradientStop::new(1.0, Color::WHITE),
        ];
        let fill = LinearGradient::new(&stops);
        let mut path = new_renderer(VecBuffer::new(128, 64), renderer_config()).strategy(S::default());
        let mut reference = new_renderer(VecBuffer::new(128, 64), renderer_config()).strategy(S::default());
        let mut builder = PathBuilder::new();
        builder.move_to(10.0, 30.0).line_to(110.0, 30.0);
        builder
            .path()
            .fill(fill)
            .stroke(Stroke::new(2.0).miter_limit(32.0))
            .paint(&mut path);
        Rectangle::new()
            .background(fill)
            .paint(LogicalRect::new(10.0, 29.0, 100.0, 2.0), &mut reference);
        path.render(0);
        reference.render(0);
        assert_eq!(path.buffer().pixels(), reference.buffer().pixels());
    }
    check::<Direct>();
    check::<Scanline>();
}

#[test]
fn stroke_joins_shape_the_outer_corner() {
    // a mitered l covers two overlapping bars and bevel and round joins trim its outer corner
    let render = |join| {
        let mut renderer = new_renderer(VecBuffer::<BgrPixel>::new(40, 40), renderer_config());
        let mut builder = PathBuilder::new();
        builder.move_to(10.0, 10.0).line_to(30.0, 10.0).line_to(30.0, 30.0);
        builder
            .path()
            .fill(Color::WHITE)
            .stroke(Stroke::new(4.0).join(join))
            .paint(&mut renderer);
        renderer.render(0);
        renderer
            .buffer()
            .pixels()
            .iter()
            .map(|pixel| pixel.red)
            .collect::<Vec<_>>()
    };
    let mut reference = new_renderer(VecBuffer::<BgrPixel>::new(40, 40), renderer_config());
    for area in [
        LogicalRect::new(10.0, 8.0, 22.0, 4.0),
        LogicalRect::new(28.0, 8.0, 4.0, 22.0),
    ] {
        Rectangle::new().background(Color::WHITE).paint(area, &mut reference);
    }
    reference.render(0);
    let reference = reference
        .buffer()
        .pixels()
        .iter()
        .map(|pixel| pixel.red)
        .collect::<Vec<_>>();
    let miter = render(Join::Miter);
    assert_eq!(miter, reference);
    let bevel = render(Join::Bevel);
    let round = render(Join::Round);
    let corner = [8 * 40 + 31, 8 * 40 + 30, 9 * 40 + 31];
    for (index, (bevel, round)) in bevel.iter().zip(&round).enumerate() {
        if !corner.contains(&index) {
            assert_eq!((*bevel, *round), (reference[index], reference[index]), "pixel {index}");
        }
    }
    // the bevel diagonal misses the corner pixel and halves its neighbors while the arc lies between
    assert_eq!(bevel[corner[0]], 0);
    for &index in &corner[1..] {
        assert!((120..=136).contains(&bevel[index]), "{}", bevel[index]);
    }
    for index in corner {
        assert!(
            bevel[index] < round[index] && round[index] < 255,
            "{} {}",
            bevel[index],
            round[index]
        );
    }
}

#[test]
fn thick_strokes_on_tight_curves_stay_solid_and_round() {
    let render = |size: usize, radius: f32, width: f32| {
        let mut renderer = new_renderer(VecBuffer::<BgrPixel>::new(size, size), renderer_config());
        let center = size as f32 * 0.5;
        let mut builder = PathBuilder::new();
        builder.circle(center, center, radius);
        builder
            .path()
            .fill(Color::WHITE)
            .stroke(Stroke::new(width))
            .paint(&mut renderer);
        renderer.render(0);
        renderer
            .buffer()
            .pixels()
            .iter()
            .enumerate()
            .map(|(index, pixel)| {
                let x = (index % size) as f32 + 0.5 - center;
                let y = (index / size) as f32 + 0.5 - center;
                (math::sqrtf(x * x + y * y), pixel.red)
            })
            .collect::<Vec<_>>()
    };
    // a stroke wider than its curve covers the center instead of cancelling there
    for (distance, red) in render(300, 100.0, 240.0) {
        if distance < 200.0 {
            assert_eq!(red, 255, "{distance}");
        }
    }
    // the outer rail stays within a third of a pixel of the true offset
    for (distance, red) in render(100, 10.0, 60.0) {
        let expected = (40.5 - distance).clamp(0.0, 1.0) * 255.0;
        assert!((f32::from(red) - expected).abs() <= 85.0, "{distance} {red}");
    }
}

#[test]
fn stroke_reversals_draw_one_join() {
    let render = |builder: &PathBuilder, stroke: Stroke| {
        let mut renderer = new_renderer(VecBuffer::<BgrPixel>::new(40, 40), renderer_config());
        builder.path().fill(Color::WHITE).stroke(stroke).paint(&mut renderer);
        renderer.render(0);
        renderer
            .buffer()
            .pixels()
            .iter()
            .map(|pixel| pixel.red)
            .collect::<Vec<_>>()
    };
    // turning straight back rounds only the far end like a round cap would
    let mut reversal = PathBuilder::new();
    reversal.move_to(10.0, 20.0).line_to(30.0, 20.0).line_to(10.0, 20.0);
    let reversal = render(&reversal, Stroke::new(8.0).join(Join::Round));
    let mut line = PathBuilder::new();
    line.move_to(10.0, 20.0).line_to(30.0, 20.0);
    let line = render(&line, Stroke::new(8.0).cap(Cap::Round));
    for (index, (reversal, line)) in reversal.iter().zip(&line).enumerate() {
        if index % 40 >= 20 {
            assert_eq!(reversal, line, "pixel {index}");
        }
    }
}

#[test]
fn strokes_skip_tiny_segments_without_gaps() {
    let mut renderer = new_renderer(VecBuffer::<BgrPixel>::new(40, 40), renderer_config());
    let mut builder = PathBuilder::new();
    // steps shorter than the skip threshold must not open the outline
    builder.move_to(2.0, 10.0).line_to(10.0, 10.0);
    for step in 1..=2000 {
        builder.line_to(10.0, 10.0 + step as f32 * 5e-6);
    }
    builder.line_to(20.0, 10.01);
    // a subpath that only has tiny steps still draws its cap dot
    builder.move_to(10.0, 30.0).line_to(10.0, 30.0 + 5e-6);
    builder
        .path()
        .fill(Color::WHITE)
        .stroke(Stroke::new(6.0).cap(Cap::Round))
        .paint(&mut renderer);
    renderer.render(0);
    let pixels = renderer.buffer().pixels();
    for (index, pixel) in pixels.iter().enumerate() {
        if index % 40 >= 26 {
            assert_eq!(pixel.red, 0, "pixel {index}");
        }
    }
    assert_eq!(pixels[30 * 40 + 10].red, 255);
}

#[test]
fn degenerate_geometry_stays_bounded() {
    let render = |width: usize, height: usize, build: &dyn Fn(&mut PathBuilder), stroke: Option<Stroke>| {
        let mut renderer = new_renderer(VecBuffer::<BgrPixel>::new(width, height), renderer_config());
        let mut builder = PathBuilder::new();
        build(&mut builder);
        let mut path = builder.path().fill(Color::WHITE);
        if let Some(stroke) = stroke {
            path = path.stroke(stroke);
        }
        path.paint(&mut renderer);
        renderer.render(0);
        renderer
            .buffer()
            .pixels()
            .iter()
            .map(|pixel| pixel.red)
            .collect::<Vec<_>>()
    };
    // a nearly vertical edge deposits exactly one winding per row however its extent rounds
    let pixels = render(
        1104,
        40,
        &|path| {
            path.move_to(0.0, 0.0)
                .line_to(2.0, 0.0)
                .line_to(2.0, 1.0)
                .line_to(0.0, 1.0)
                .close();
            path.move_to(999.9993, 0.68)
                .line_to(1_000.002_9, 37.23)
                .line_to(1020.0, 37.23)
                .line_to(1020.0, 0.68)
                .close();
            path.move_to(1100.0, 0.0)
                .line_to(1101.0, 0.0)
                .line_to(1101.0, 1.0)
                .close();
        },
        None,
    );
    assert!(pixels[7 * 1104 + 1021..7 * 1104 + 1100].iter().all(|&red| red == 0));
    // a bend too tight for the flattened pieces to share a miter rounds instead of spiking
    let pixels = render(
        160,
        160,
        &|path| {
            path.move_to(100.0, 100.0).quad_to(108.0, 100.0, 100.0, 100.5);
        },
        Some(Stroke::new(36.0)),
    );
    assert!(
        pixels
            .chunks_exact(160)
            .all(|row| row[124..].iter().all(|&red| red == 0))
    );
    // a curve that turns straight back keeps the round end of its stroke
    let pixels = render(
        200,
        300,
        &|path| {
            path.move_to(50.0, 50.0).quad_to(160.0, 270.0, 50.0, 50.0);
        },
        Some(Stroke::new(40.0).join(Join::Round)),
    );
    assert_eq!(pixels[173 * 200 + 111], 255);
    // a hairpin keeps its rounded tip whatever join the stroke asks for between verbs
    let pixels = render(
        140,
        100,
        &|path| {
            path.move_to(10.0, 50.0).quad_to(200.0, 51.0, 10.0, 52.0);
        },
        Some(Stroke::new(20.0).join(Join::Bevel)),
    );
    assert_eq!(pixels[51 * 140 + 110], 255);
    // caps sit square to the curve where it ends rather than to its last chord
    let pixels = render(
        120,
        120,
        &|path| {
            path.move_to(30.0, 85.0).cubic_to(53.0, -4.0, 69.0, 80.0, 58.0, 80.0);
        },
        Some(Stroke::new(40.0)),
    );
    assert_eq!((pixels[98 * 120 + 56], pixels[98 * 120 + 60]), (0, 255));
    // a piece whose rails cross at an inflection strokes as its chord instead of cancelling
    let pixels = render(
        200,
        200,
        &|path| {
            path.move_to(100.0, 150.0)
                .line_to(100.0, 100.0)
                .cubic_to(100.000_67, 99.97, 100.141_33, 100.03, 100.145, 100.0);
        },
        Some(Stroke::new(40.0)),
    );
    assert_eq!(pixels[101 * 200 + 114], 255);
    // an end tangent lost to rounding falls back to the last step instead of flipping the cap
    let pixels = render(
        11000,
        40,
        &|path| {
            path.move_to(0.0, 20.0)
                .cubic_to(-0.000_488_281_25, 20.0, 10_919.999, 20.0, 10_919.999, 20.0);
        },
        Some(Stroke::new(20.0)),
    );
    assert_eq!(pixels[20 * 11000 + 10925], 0);
    // geometry that overflows once scaled draws nothing instead of leaking winding across rows
    let pixels = render(
        200,
        200,
        &|path| {
            path.move_to(0.0, 150.0).cubic_to(2e38, 150.0, 0.0, 150.0, 100.0, 150.0);
        },
        Some(Stroke::new(20.0)),
    );
    assert!(pixels[100 * 200..].iter().all(|&red| red == 0));
    // thick strokes split curves by how far they turn so an inflection keeps its offset
    let pixels = render(
        200,
        200,
        &|path| {
            path.move_to(100.0, 100.0)
                .cubic_to(100.33, 100.08, 100.67, 100.0, 101.0, 100.08);
        },
        Some(Stroke::new(40.0)),
    );
    assert_eq!(pixels[118 * 200 + 99], 255);
    // a curve tighter than its stroke sweeps the normal through both sides so the inner fan stays solid
    let pixels = render(
        128,
        128,
        &|path| {
            path.move_to(46.0, 50.0).quad_to(50.0, 42.0, 54.0, 50.0);
        },
        Some(Stroke::new(80.0)),
    );
    assert!(
        [60 * 128 + 50, 70 * 128 + 49, 80 * 128 + 50]
            .iter()
            .all(|&index| pixels[index] == 255)
    );
}

#[test]
fn dashed_strokes_follow_the_pattern() {
    let render = |build: &dyn Fn(&mut PathBuilder), stroke: Stroke| {
        let mut renderer = new_renderer(VecBuffer::<BgrPixel>::new(100, 100), renderer_config());
        let mut builder = PathBuilder::new();
        build(&mut builder);
        builder.path().fill(Color::WHITE).stroke(stroke).paint(&mut renderer);
        renderer.render(0);
        renderer
            .buffer()
            .pixels()
            .iter()
            .map(|pixel| pixel.red)
            .collect::<Vec<_>>()
    };
    let line = |path: &mut PathBuilder| {
        path.move_to(0.0, 20.5).line_to(100.0, 20.5);
    };
    // dashes and gaps alternate from the offset and an odd pattern repeats to stay alternating
    let pixels = render(&line, Stroke::new(4.0).dash(&[10.0, 10.0]).dash_offset(5.0));
    let row = |x: usize| pixels[20 * 100 + x];
    assert_eq!([row(2), row(7), row(17), row(27), row(37)], [255, 0, 255, 0, 255]);
    let pixels = render(&line, Stroke::new(4.0).dash(&[10.0]));
    let row = |x: usize| pixels[20 * 100 + x];
    assert_eq!([row(5), row(15), row(25)], [255, 0, 255]);
    // zero length dashes draw their caps as dots
    let pixels = render(&line, Stroke::new(4.0).cap(Cap::Round).dash(&[0.0, 20.0]));
    let row = |x: usize| pixels[20 * 100 + x];
    assert_eq!([row(0), row(20), row(30), row(40)], [255, 255, 0, 255]);
    // a dash starting on a corner runs along the next side
    let pixels = render(
        &|path| {
            path.rect(LogicalRect::new(10.0, 10.0, 20.0, 20.0));
        },
        Stroke::new(6.0).dash(&[10.0, 10.0]),
    );
    assert_eq!([pixels[8 * 100 + 31], pixels[12 * 100 + 31]], [0, 255]);
    // a dashed circle stays within its ring
    let pixels = render(
        &|path| {
            path.circle(50.0, 50.0, 30.0);
        },
        Stroke::new(6.0)
            .cap(Cap::Square)
            .dash(&[7.0, 5.0, 1.0, 5.0])
            .dash_offset(3.0),
    );
    for (index, &red) in pixels.iter().enumerate() {
        let (x, y) = ((index % 100) as f32 - 49.5, (index / 100) as f32 - 49.5);
        let distance = math::sqrtf(x * x + y * y);
        if !(25.0..35.5).contains(&distance) {
            assert_eq!(red, 0, "{index}");
        }
    }
    assert!(pixels.iter().filter(|&&red| red == 255).count() > 500);
}

#[test]
fn zero_length_strokes_respect_caps() {
    // a repeated point and a bare close both mark a zero length subpath
    for (cap, close) in [Cap::Butt, Cap::Round, Cap::Square]
        .into_iter()
        .flat_map(|cap| [(cap, false), (cap, true)])
    {
        let mut renderer = new_renderer(VecBuffer::<BgrPixel>::new(24, 24), renderer_config());
        let mut builder = PathBuilder::new();
        builder.move_to(10.0, 10.0);
        if close {
            builder.close();
        } else {
            builder.line_to(10.0, 10.0);
        }
        builder
            .path()
            .fill(Color::WHITE)
            .stroke(Stroke::new(6.0).cap(cap))
            .paint(&mut renderer);
        renderer.render(0);
        let pixels = renderer.buffer().pixels();
        match cap {
            Cap::Butt => assert!(pixels.iter().all(|pixel| pixel.red == 0)),
            Cap::Square => assert_eq!(pixels.iter().filter(|pixel| pixel.red == 255).count(), 36),
            Cap::Round => {
                assert_eq!(pixels[10 * 24 + 10].red, 255);
                assert!(pixels[7 * 24 + 7].red < 100);
                let area = pixels.iter().map(|pixel| u32::from(pixel.red)).sum::<u32>();
                assert!((6500..=7500).contains(&area), "{area}");
            }
        }
    }
}

#[test]
fn compound_paths_accumulate_coverage_across_contours() {
    fn check<S: RenderStrategy<VecBuffer<BgrPixel>> + Default>() {
        let mut renderer = new_renderer(VecBuffer::new(16, 16), renderer_config()).strategy(S::default());
        let mut render = |builder: &PathBuilder, rule| {
            Rectangle::new()
                .background(Color::BLACK)
                .paint(LogicalRect::new(0.0, 0.0, 16.0, 16.0), &mut renderer);
            builder.path().fill(Color::WHITE).rule(rule).paint(&mut renderer);
            renderer.render(0);
            renderer.buffer().pixels().to_vec()
        };
        let red = |pixels: Vec<BgrPixel>| pixels.iter().map(|pixel| pixel.red).collect::<Vec<_>>();
        // contours sum signed area before the fill rule like vello_cpu and zeno
        // so coincident edges double their coverage while interiors stay exact
        let mut single = PathBuilder::new();
        single.rect(LogicalRect::new(2.5, 2.5, 4.0, 4.0));
        let single_red = red(render(&single, FillRule::NonZero));
        let doubled = single_red.iter().map(|red| red.saturating_mul(2)).collect::<Vec<_>>();
        let mut double = single.clone();
        double.rect(LogicalRect::new(2.5, 2.5, 4.0, 4.0));
        assert_eq!(red(render(&double, FillRule::NonZero)), doubled);
        let folded = single_red
            .iter()
            .zip(&doubled)
            .map(|(&single, &doubled)| if single == 255 { 0 } else { doubled })
            .collect::<Vec<_>>();
        assert_eq!(red(render(&double, FillRule::EvenOdd)), folded);
        // rows clear of horizontal edges resolve overlaps exactly
        double.clear();
        double
            .rect(LogicalRect::new(2.5, 2.5, 4.0, 4.0))
            .rect(LogicalRect::new(4.5, 2.5, 4.0, 4.0));
        single.clear();
        single.rect(LogicalRect::new(2.5, 2.5, 6.0, 4.0));
        let interior = |pixels: Vec<BgrPixel>| red(pixels)[3 * 16..6 * 16].to_vec();
        assert_eq!(
            interior(render(&double, FillRule::NonZero)),
            interior(render(&single, FillRule::NonZero))
        );
        single.clear();
        single
            .rect(LogicalRect::new(2.5, 2.5, 2.0, 4.0))
            .rect(LogicalRect::new(6.5, 2.5, 2.0, 4.0));
        assert_eq!(
            interior(render(&double, FillRule::EvenOdd)),
            interior(render(&single, FillRule::NonZero))
        );
        single.clear();
        single
            .move_to(0.78125, 3.34375)
            .line_to(10.28125, 15.40625)
            .line_to(-1.6875, 10.9375)
            .close();
        double = single.clone();
        double.rect(LogicalRect::new(20.0, 1.5, 1.0, 1.0));
        assert_eq!(render(&single, FillRule::NonZero), render(&double, FillRule::NonZero));
        single.clear();
        single
            .move_to(0.8, 0.0)
            .line_to(f32::from_bits(0.8_f32.to_bits() + 1), 1e9)
            .line_to(10.0, 1e9)
            .line_to(10.0, 0.0)
            .close();
        let pixels = render(&single, FillRule::NonZero);
        assert!(pixels.chunks_exact(16).all(|row| row[0].red == 51));
    }
    check::<Direct>();
    check::<Scanline>();
}

#[test]
fn paths_continue_after_close_across_redraws() {
    fn check<S: RenderStrategy<VecBuffer<BgrPixel>> + Default>() {
        let mut incremental = new_renderer(VecBuffer::new(36, 36), renderer_config()).strategy(S::default());
        let mut reference = new_renderer(VecBuffer::new(36, 36), renderer_config()).strategy(S::default());
        incremental.set_scale(1.5);
        reference.set_scale(1.5);
        for offset in [0.0, -6.0] {
            let mut implicit = PathBuilder::new();
            implicit
                .move_to(4.0 + offset, 4.0)
                .line_to(8.0, 4.0)
                .line_to(8.0, 8.0)
                .close();
            let mut explicit = implicit.clone();
            explicit.move_to(4.0 + offset, 4.0);
            for builder in [&mut implicit, &mut explicit] {
                builder.quad_to(16.0, 4.0, 16.0, 16.0).line_to(4.0, 16.0).close();
            }
            explicit.move_to(4.0 + offset, 4.0);
            for builder in [&mut implicit, &mut explicit] {
                builder.cubic_to(12.0, -4.0, 24.0, 8.0, 14.0, 20.0).close();
            }
            for stroke in [None, Some(Stroke::new(1.5).cap(Cap::Round))] {
                for (renderer, builder, age) in [(&mut incremental, &implicit, 1), (&mut reference, &explicit, 0)] {
                    Rectangle::new()
                        .background(Color::BLACK)
                        .paint(LogicalRect::new(0.0, 0.0, 24.0, 24.0), renderer);
                    builder.path().fill(Color::WHITE).stroke(stroke).paint(renderer);
                    renderer.render(age);
                }
                assert_eq!(
                    incremental.buffer().pixels(),
                    reference.buffer().pixels(),
                    "offset {offset}, stroke {stroke:?}"
                );
            }
        }
    }
    check::<Direct>();
    check::<Scanline>();
}
