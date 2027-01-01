use std::time::Duration;

use blit::{
    Constraints, Content, Context, Easing, Intrinsic, Key, Motion, Rect, Scalar, Scope, Sides, Size, Tree, Tween, Ui,
    input::{Input, TouchPhase},
};
use blit_widget::{
    Resize, Split,
    layout::{Align, Justify, Sizing, absolute, absolute::Anchor, center, flex, grid, wrap},
    resize, split,
};

struct Cells;

impl Context for Cells {
    type Scalar = i32;
    type Platform = Self;

    fn platform(&self) -> &Self {
        self
    }

    fn platform_mut(&mut self) -> &mut Self {
        self
    }
}

fn area<C: Context>(tree: &Tree<C>, key: impl Key) -> Option<Rect<C::Scalar>> {
    tree.find(Scope::ROOT, key).and_then(|id| tree.area(id))
}

fn layout_frame<C: Context, R>(tree: &mut Tree<C>, context: &mut C, mut build: impl FnMut(Ui<'_, C>) -> R) -> R {
    let mut output = None;
    tree.build(context, Duration::ZERO, Input::None, |ui| output = Some(build(ui)));
    tree.layout(context);
    output.unwrap()
}

#[derive(Clone, Copy)]
struct BoxContent<T>(Size<T>);

impl<C: Context<Scalar = T>, T: Scalar> Content<C> for BoxContent<T> {
    fn insert(self, ui: &mut Ui<'_, C>) {
        ui.intrinsic(self.0);
    }
}

#[derive(Clone, Copy)]
struct ResponsiveContent;

impl<C: Context> Content<C> for ResponsiveContent {
    fn insert(self, ui: &mut Ui<'_, C>) {
        ui.measure(|_, max| {
            let narrow = max.width.is_some_and(|w| w < C::Scalar::from_f32(10.0));
            let min = Size::new(
                C::Scalar::from_f32(4.0),
                C::Scalar::from_f32(if narrow { 2.0 } else { 1.0 }),
            );
            let natural = Size::new(
                C::Scalar::from_f32(if narrow { 4.0 } else { 10.0 }),
                C::Scalar::from_f32(if narrow { 2.0 } else { 1.0 }),
            );
            Intrinsic::new(min, natural)
        });
    }
}

#[test]
fn absolute_percentages_use_the_target() {
    let mut tree = Tree::new(Size::new(10.0, 4.0));
    let id = 1000;
    layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
        let mut root = ui.layout(()).pad(Sides {
            left: 2.0,
            right: 2.0,
            top: 1.0,
            bottom: 1.0,
        });
        let mut target = root.child().key(Scope::ROOT, 1).ui();
        let target_id = target.id();
        target.insert(BoxContent(Size::new(6.0, 2.0)));
        drop(target);
        root.child()
            .key(Scope::ROOT, id)
            .place(
                target_id,
                absolute::place()
                    .target_anchor(Anchor::BottomRight)
                    .width(absolute::Sizing::Percent(0.5))
                    .height(absolute::Sizing::Percent(1.0)),
            )
            .insert(());
    });
    assert_eq!(area(&tree, id), Some(Rect::new(8.0, 3.0, 3.0, 2.0)));
}

#[test]
fn absolute_flips_then_clamps_into_the_screen() {
    let popup = 1001;
    let mut tree = Tree::new(Size::new(20, 10));
    layout_frame(&mut tree, &mut Cells, |ui: Ui<'_, Cells>| {
        let mut root = ui.layout(flex::column().justify(Justify::End));
        let mut target = root.child().key(Scope::ROOT, 1).ui();
        let target_id = target.id();
        target.insert(BoxContent(Size::new(6, 2)));
        drop(target);
        // flips above and clamps x
        root.child()
            .key(Scope::ROOT, popup)
            .place(
                target_id,
                absolute::place()
                    .target_anchor(Anchor::BottomLeft)
                    .x(18)
                    .width(4)
                    .height(4)
                    .flip(true)
                    .clamp(true),
            )
            .insert(());
    });
    assert_eq!(area(&tree, popup), Some(Rect::new(16, 4, 4, 4)));
}

#[test]
fn flex_remeasures_constraint_dependent_content() {
    let mut tree = Tree::new(Size::new(5.0, 10.0));
    let mut context = ();
    let child = 1002;
    layout_frame(&mut tree, &mut context, |ui: Ui<'_, ()>| {
        let mut row = ui.layout(flex::row().align(Align::Start));
        row.child()
            .key(Scope::ROOT, child)
            .item(flex::item().width(Sizing::Grow))
            .insert(ResponsiveContent);
    });
    assert_eq!(area(&tree, child).unwrap().size(), Size::new(5.0, 2.0));
}

#[test]
fn parent_items_allocate_and_component_bounds_constrain_each_axis() {
    for wrapping in [false, true] {
        let mut tree = Tree::new(Size::uniform(100.0));
        let inherited = 1003;
        let fixed = 1004;
        let fit = 1005;
        let height = Constraints::new().height(6.0);
        layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
            if wrapping {
                let mut row = ui.layout(wrap::horizontal());
                row.child()
                    .key(Scope::ROOT, inherited)
                    .item(wrap::item().width(Sizing::Grow))
                    .layout(())
                    .constrain(height);
                row.child()
                    .key(Scope::ROOT, fixed)
                    .item(wrap::item().width(20.0).height(9.0))
                    .layout(())
                    .constrain(height);
                let mut c = row
                    .child()
                    .key(Scope::ROOT, fit)
                    .item(wrap::item().width(Sizing::Fit))
                    .layout(());
                c.constrain(height);
                c.child().insert(BoxContent(Size::uniform(10.0)));
            } else {
                let mut row = ui.layout(flex::row());
                row.child()
                    .key(Scope::ROOT, inherited)
                    .item(flex::item().weight(2.0).width(Sizing::Grow))
                    .layout(())
                    .constrain(height);
                row.child()
                    .key(Scope::ROOT, fixed)
                    .item(flex::item().width(20.0).height(9.0))
                    .layout(())
                    .constrain(height);
                let mut c = row
                    .child()
                    .key(Scope::ROOT, fit)
                    .item(flex::item().width(Sizing::Fit))
                    .layout(());
                c.constrain(height);
                c.child().insert(BoxContent(Size::uniform(10.0)));
            }
        });
        assert_eq!(area(&tree, inherited).unwrap().size(), Size::new(70.0, 6.0));
        assert_eq!(area(&tree, fixed).unwrap().size(), Size::new(20.0, 6.0));
        assert_eq!(area(&tree, fit).unwrap().size(), Size::new(10.0, 6.0));
    }
}

#[test]
fn explicit_items_and_grid_accept_custom_layouts() {
    struct Plain;

    impl blit::Layout<()> for Plain {
        type Item = ();

        fn measure(&self, _: &mut blit::LayoutCx<'_, ()>, _: blit::Axis) -> Intrinsic<f32> {
            Intrinsic::exact(10.0)
        }

        fn distribute(&self, _: &mut blit::LayoutCx<'_, ()>, _: blit::Axis, _: f32) {}
    }

    for use_grid in [false, true] {
        let child = 1006;
        let mut tree = Tree::new(Size::uniform(100.0));
        layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
            if use_grid {
                ui.layout(grid::new(1)).child().key(Scope::ROOT, child).layout(Plain);
            } else {
                ui.layout(flex::row())
                    .child()
                    .key(Scope::ROOT, child)
                    .item(flex::item().width(10.0).height(10.0))
                    .layout(Plain);
            }
        });
        assert_eq!(
            area(&tree, child).unwrap().size(),
            Size::new(if use_grid { 100.0 } else { 10.0 }, 10.0)
        );
    }
}

#[test]
fn flex_cross_grow_uses_fit_siblings_under_loose_constraints() {
    let mut tree = Tree::new(Size::new(100.0, 100.0));
    let header = 1007;
    let body = 1008;
    layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
        let mut column = ui.layout(flex::column().align(Align::Stretch));
        {
            let mut row = column.child().key(Scope::ROOT, header).layout(flex::row());
            row.child()
                .item(flex::item().grow())
                .insert(BoxContent(Size::uniform(10.0)));
            row.child().insert(BoxContent(Size::uniform(10.0)));
        }
        column
            .child()
            .key(Scope::ROOT, body)
            .item(flex::item().height(Sizing::Grow))
            .insert(BoxContent(Size::ZERO));
    });
    assert_eq!(area(&tree, header).unwrap().height, 10.0);
    assert_eq!(area(&tree, body).unwrap().height, 90.0);
}

#[test]
fn flex_defers_nested_grow_children_until_cross_size_is_known() {
    use blit::{Axis, Layout, LayoutCx};

    #[derive(Default)]
    struct CountContext([usize; 3]);

    impl Context for CountContext {
        type Scalar = f32;
        type Platform = Self;

        fn platform(&self) -> &Self {
            self
        }

        fn platform_mut(&mut self) -> &mut Self {
            self
        }
    }

    struct CountedFlex(flex::Layout<f32>, usize);

    impl Layout<CountContext> for CountedFlex {
        type Item = flex::Item<f32>;

        fn measure(&self, cx: &mut LayoutCx<'_, CountContext, Self::Item>, axis: Axis) -> Intrinsic<f32> {
            self.0.measure(cx, axis)
        }

        fn distribute(&self, cx: &mut LayoutCx<'_, CountContext, Self::Item>, axis: Axis, extent: f32) {
            if axis == Axis::Vertical {
                cx.context_mut().0[self.1] += 1;
            }
            self.0.distribute(cx, axis, extent)
        }
    }

    let leaf = 1009;
    let sibling = 1010;
    let branch_id = 1011;
    for axis in [Axis::Horizontal, Axis::Vertical] {
        for cross_fixed in [false, true] {
            let screen = Size::new(100.0, 80.0);
            let mut tree = Tree::new(screen);
            let mut context = CountContext::default();
            layout_frame(&mut tree, &mut context, |ui: Ui<'_, CountContext>| {
                let mut outer = ui.layout(flex::column().align(Align::Start));
                let root_item = match axis {
                    Axis::Horizontal => flex::item().width(Sizing::Grow),
                    Axis::Vertical => flex::item().height(Sizing::Grow),
                };
                let mut root = outer
                    .child()
                    .item(root_item)
                    .layout(CountedFlex(flex::new(axis).gap(4.0), 0))
                    .pad(2.0);
                let grow_item = match (axis, cross_fixed) {
                    (_, true) => flex::item().grow(),
                    (Axis::Horizontal, false) => flex::item().width(Sizing::Grow),
                    (Axis::Vertical, false) => flex::item().height(Sizing::Grow),
                };
                {
                    let mut branch = root
                        .child()
                        .key(Scope::ROOT, branch_id)
                        .item(grow_item)
                        .layout(CountedFlex(flex::new(axis), 1))
                        .pad(1.0);
                    let mut nested = branch
                        .child()
                        .item(grow_item)
                        .layout(CountedFlex(
                            flex::new(axis).align(if cross_fixed { Align::Stretch } else { Align::Start }),
                            2,
                        ))
                        .pad(1.0);
                    nested
                        .child()
                        .key(Scope::ROOT, leaf)
                        .insert(BoxContent(Size::uniform(10.0)));
                }
                let cross = if cross_fixed { Sizing::Fixed(40.0) } else { Sizing::Grow };
                let item = match axis {
                    Axis::Horizontal => flex::item().width(10.0).height(cross),
                    Axis::Vertical => flex::item().width(cross).height(10.0),
                };
                root.child()
                    .key(Scope::ROOT, sibling)
                    .item(item)
                    .insert(BoxContent(Size::ZERO));
            });
            assert_eq!(context.0, [1; 3]);
            assert_eq!(
                axis.other().extent(area(&tree, leaf).unwrap().size()),
                if cross_fixed { 36.0 } else { 10.0 }
            );
            assert_eq!(
                axis.other().extent(area(&tree, sibling).unwrap().size()),
                if cross_fixed { 40.0 } else { 14.0 }
            );
            assert_eq!(
                axis.extent(area(&tree, branch_id).unwrap().size()),
                axis.extent(screen) - 18.0
            );
        }
    }
}

#[test]
fn flex_unbounded_cross_uses_content_or_zero_for_fill_children() {
    use blit::{Axis, Layout, LayoutCx};

    struct UnboundedCross(Axis, f32);

    impl Layout<()> for UnboundedCross {
        type Item = ();

        fn measure(&self, cx: &mut LayoutCx<'_, ()>, axis: Axis) -> Intrinsic<f32> {
            let child = cx.children().next().unwrap();
            let intrinsic = cx.intrinsic(child, axis);
            if axis == self.0.other() {
                intrinsic.max(Intrinsic::exact(self.1))
            } else {
                intrinsic
            }
        }

        fn distribute(&self, cx: &mut LayoutCx<'_, ()>, axis: Axis, extent: f32) {
            let child = cx.children().next().unwrap();
            if axis == self.0.other() {
                cx.set_extent(child, cx.intrinsic(child, axis).natural.max(self.1));
            } else {
                cx.set_extent(child, extent);
            }
            cx.set_offset(child, 0.0);
        }
    }

    let fit = 1012;
    let grow = 1013;
    for axis in [Axis::Horizontal, Axis::Vertical] {
        for minimum in [0.0, 40.0] {
            for include_fit in [false, true] {
                for (main, main_constraints) in [
                    (Sizing::Fixed(10.0), Constraints::new()),
                    (Sizing::Fit, Constraints::new().max_axis(axis, 10.0)),
                    (Sizing::Percent(0.25), Constraints::new()),
                    (Sizing::Grow, Constraints::new()),
                ] {
                    let mut tree = Tree::new(Size::new(100.0, 80.0));
                    layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
                        let mut outer = ui.layout(UnboundedCross(axis, minimum));
                        let mut flex = outer.child().layout(flex::new(axis)).pad(2.0);
                        for (id, main, sizing, constraints) in [
                            (grow, main, Sizing::Grow, main_constraints.max_axis(axis.other(), 8.0)),
                            (
                                fit,
                                Sizing::Fixed(10.0),
                                Sizing::Fit,
                                Constraints::new()
                                    .min_axis(axis.other(), 3.0)
                                    .max_axis(axis.other(), 12.0),
                            ),
                        ] {
                            if id == fit && !include_fit {
                                continue;
                            }
                            let item = match axis {
                                Axis::Horizontal => flex::item().width(main).height(sizing),
                                Axis::Vertical => flex::item().width(sizing).height(main),
                            };
                            flex.child()
                                .key(Scope::ROOT, id)
                                .item(item)
                                .ui()
                                .constrain(constraints)
                                .insert(BoxContent(Size::uniform(50.0)));
                        }
                    });
                    if include_fit {
                        assert_eq!(axis.other().extent(area(&tree, fit).unwrap().size()), 12.0);
                    }
                    assert_eq!(axis.other().extent(area(&tree, grow).unwrap().size()), 8.0);
                }
            }
        }
    }
}

#[test]
fn flex_distributes_growing_space() {
    let mut tree = Tree::new(Size::new(100.0, 20.0));
    let mut context = ();
    let fixed = 1014;
    let grow = 1015;
    layout_frame(&mut tree, &mut context, |ui: Ui<'_, ()>| {
        let mut row = ui.layout(flex::row().gap(4.0));
        row.child()
            .key(Scope::ROOT, fixed)
            .item(flex::item().width(20.0))
            .insert(BoxContent(Size::new(1.0, 10.0)));
        row.child()
            .key(Scope::ROOT, grow)
            .item(flex::item().width(Sizing::Grow))
            .insert(BoxContent(Size::new(1.0, 10.0)));
    });
    assert_eq!(area(&tree, fixed).unwrap().width, 20.0);
    assert_eq!(area(&tree, grow).unwrap().width, 76.0);
}

#[test]
fn flex_respects_growth_caps() {
    let mut tree = Tree::new(Size::new(15.0, 1.0));
    let ids = [1016, 1017, 1018];
    layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
        let mut row = ui.layout(flex::row().align(Align::Start));
        let caps = [
            Constraints::new().max_width(2.0),
            Constraints::new().max_width(4.0),
            Constraints::new(),
        ];
        for (id, constraints) in ids.into_iter().zip(caps) {
            row.child()
                .key(Scope::ROOT, id)
                .item(flex::item().width(Sizing::Grow))
                .ui()
                .constrain(constraints)
                .insert(BoxContent(Size::uniform(1.0)));
        }
    });
    assert_eq!(ids.map(|id| area(&tree, id).unwrap().width), [2.0, 4.0, 9.0]);
}

#[test]
fn flex_size_motion_preserves_exact_overflow_and_reflows_siblings() {
    let mut tree = Tree::new(Size::new(4.0, 2.0));
    let animated = 1019;
    let sibling = 1020;
    let mut render = |extent, time| {
        tree.build(&mut (), time, Input::None, |ui: Ui<'_, ()>| {
            let mut row = ui.layout(flex::row());
            row.child()
                .key(Scope::ROOT, animated)
                .item(flex::item().width(extent).height(extent))
                .ui()
                .motion(Motion::new(Tween::new(1.0, Easing::LINEAR)).size())
                .insert(BoxContent(Size::ZERO));
            row.child()
                .key(Scope::ROOT, sibling)
                .item(flex::item().width(1.0).height(1.0))
                .insert(BoxContent(Size::ZERO));
        });
        tree.layout(&mut ());
        (area(&tree, animated).unwrap().size(), area(&tree, sibling).unwrap().x)
    };

    assert_eq!(render(1.0, Duration::ZERO), (Size::uniform(1.0), 1.0));
    assert_eq!(render(5.0, Duration::ZERO), (Size::uniform(1.0), 1.0));
    assert_eq!(render(5.0, Duration::from_millis(500)), (Size::uniform(3.0), 3.0));
    assert_eq!(render(5.0, Duration::from_secs(1)), (Size::uniform(5.0), 5.0));
}

#[test]
fn empty_layouts_keep_padding() {
    let mut tree = Tree::new(Size::new(20, 10));
    let ids = [1021, 1022, 1023];
    layout_frame(&mut tree, &mut Cells, |ui: Ui<'_, Cells>| {
        let mut root = ui.layout(flex::row().align(Align::Start));
        let padding = Sides::all(2);
        root.child().key(Scope::ROOT, ids[0]).layout(flex::row()).pad(padding);
        root.child()
            .key(Scope::ROOT, ids[1])
            .layout(wrap::horizontal())
            .pad(padding);
        root.child().key(Scope::ROOT, ids[2]).layout(grid::new(2)).pad(padding);
    });
    assert_eq!(ids.map(|id| area(&tree, id).unwrap().size()), [Size::uniform(4); 3]);
}

#[test]
fn wrap_uses_exact_cell_boundaries() {
    let mut tree = Tree::new(Size::new(4096, 2));
    let last = 1024;
    layout_frame(&mut tree, &mut Cells, |ui: Ui<'_, Cells>| {
        let mut wrap = ui.layout(wrap::horizontal());
        for _ in 0..4096 {
            wrap.child().insert(BoxContent(Size::uniform(1)));
        }
        wrap.child().key(Scope::ROOT, last).insert(BoxContent(Size::uniform(1)));
    });
    assert_eq!(area(&tree, last), Some(Rect::new(0, 1, 1, 1)));
}

#[test]
fn wrap_grows_each_run_and_stretches_cross_grow() {
    let mut tree = Tree::new(Size::new(11.0, 10.0));
    let wrap_id = 1025;
    let ids = [1026, 1027, 1028];
    layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
        let mut root = ui.layout(flex::row().align(Align::Start));
        let mut wrap = root
            .child()
            .key(Scope::ROOT, wrap_id)
            .item(flex::item().width(11.0))
            .layout(wrap::horizontal().align(Align::Start));
        wrap.child()
            .key(Scope::ROOT, ids[0])
            .item(wrap::item().width(Sizing::Grow).height(Sizing::Grow))
            .ui()
            .constrain(Constraints::new().max_width(5.0))
            .insert(BoxContent(Size::new(4.0, 1.0)));
        wrap.child()
            .key(Scope::ROOT, ids[1])
            .item(wrap::item().width(Sizing::Grow))
            .insert(BoxContent(Size::new(4.0, 3.0)));
        wrap.child()
            .key(Scope::ROOT, ids[2])
            .item(wrap::item().width(Sizing::Grow))
            .insert(ResponsiveContent);
    });
    assert_eq!(area(&tree, wrap_id).unwrap().size(), Size::new(11.0, 4.0));
    assert_eq!(area(&tree, ids[0]), Some(Rect::new(0.0, 0.0, 5.0, 3.0)));
    assert_eq!(area(&tree, ids[1]), Some(Rect::new(5.0, 0.0, 5.5, 3.0)));
    assert_eq!(area(&tree, ids[2]), Some(Rect::new(0.0, 3.0, 11.0, 1.0)));
}

#[test]
fn wrap_keeps_target_runs_during_size_motions() {
    let mut tree = Tree::new(Size::new(40, 2));
    let ids: [usize; 10] = std::array::from_fn(|index| index);
    let mut render = |width, time| {
        tree.set_size(Size::new(width, 2));
        tree.build(&mut Cells, time, Input::None, |ui: Ui<'_, Cells>| {
            let mut wrap = ui.layout(wrap::horizontal().gap(1)).pad(1);
            for id in ids {
                wrap.child()
                    .key(Scope::ROOT, id)
                    .item(wrap::item().width(Sizing::Grow))
                    .ui()
                    .constrain(Constraints::new().min_width(2))
                    .motion(Motion::new(Tween::new(1.0, Easing::LINEAR)).size())
                    .insert(BoxContent(Size::uniform(1)));
            }
        });
        tree.layout(&mut Cells);
        area(&tree, ids[9]).unwrap()
    };

    assert_eq!(render(40, Duration::ZERO).y, 1);
    assert_eq!(render(38, Duration::ZERO).y, 1);
    assert_eq!(render(37, Duration::from_millis(16)).y, 1);
}

#[test]
fn wrap_shrinkwraps_animated_target_runs() {
    let mut tree = Tree::new(Size::new(20.0, 2.0));
    let wrap_id = 1029;
    let child_ids = [1030, 1031];
    let mut render = |extent, time| {
        tree.build(&mut (), time, Input::None, |ui: Ui<'_, ()>| {
            let mut root = ui.layout(flex::column().align(Align::Start));
            let mut wrap = root.child().key(Scope::ROOT, wrap_id).layout(wrap::horizontal());
            for id in child_ids {
                wrap.child()
                    .key(Scope::ROOT, id)
                    .item(wrap::item().width(extent).height(1.0))
                    .ui()
                    .motion(Motion::new(Tween::new(1.0, Easing::LINEAR)).size())
                    .insert(BoxContent(Size::ZERO));
            }
        });
        tree.layout(&mut ());
        let wrap = area(&tree, wrap_id).unwrap();
        let child = area(&tree, child_ids[1]).unwrap();
        [wrap.width, child.x, child.y]
    };

    assert_eq!(render(2.0, Duration::ZERO), [4.0, 2.0, 0.0]);
    assert_eq!(render(5.0, Duration::ZERO), [4.0, 2.0, 0.0]);
    assert_eq!(render(5.0, Duration::from_millis(500)), [7.0, 3.5, 0.0]);
    assert_eq!(render(5.0, Duration::from_secs(1)), [10.0, 5.0, 0.0]);
}

#[test]
fn percentage_children_share_rounded_space() {
    let mut tree = Tree::new(Size::new(3, 2));
    let ids = [0, 1, 2, 3];
    layout_frame(&mut tree, &mut Cells, |ui: Ui<'_, Cells>| {
        let mut column = ui.layout(flex::column().align(Align::Stretch));
        {
            let mut row = column.child().layout(flex::row().align(Align::Start));
            for id in &ids[..2] {
                row.child()
                    .key(Scope::ROOT, *id)
                    .item(flex::item().width(Sizing::Percent(0.5)).height(if *id == ids[0] {
                        Sizing::Grow
                    } else {
                        Sizing::Fit
                    }))
                    .insert(BoxContent(Size::uniform(1)));
            }
        }
        let mut row = column.child().layout(wrap::horizontal());
        for id in &ids[2..] {
            row.child()
                .key(Scope::ROOT, *id)
                .item(wrap::item().width(Sizing::Percent(0.5)))
                .insert(BoxContent(Size::uniform(1)));
        }
    });
    for index in [1, 3] {
        assert_eq!(area(&tree, ids[index]), Some(Rect::new(2, (index / 2) as i32, 1, 1)));
    }

    // bounded percent children free unused budget for fit siblings and wrap run breaks
    let mut bounded = Tree::new(Size::new(100.0, 40.0));
    layout_frame(&mut bounded, &mut (), |ui: Ui<'_, ()>| {
        let mut col = ui.layout(flex::column().align(Align::Stretch));
        {
            let mut row = col.child().layout(flex::row());
            row.child()
                .key(Scope::ROOT, 10)
                .item(flex::item().width(Sizing::Percent(0.8)))
                .ui()
                .constrain(Constraints::new().max_width(30.0))
                .insert(());
            row.child()
                .key(Scope::ROOT, 11)
                .insert(ShrinkContent(Size::new(10.0, 10.0), Size::new(70.0, 10.0)));
        }
        let mut row = col.child().layout(wrap::horizontal());
        row.child()
            .key(Scope::ROOT, 12)
            .item(wrap::item().width(Sizing::Percent(0.8)))
            .ui()
            .constrain(Constraints::new().max_width(30.0))
            .insert(());
        row.child()
            .key(Scope::ROOT, 13)
            .insert(BoxContent(Size::new(70.0, 10.0)));
    });
    assert_eq!(area(&bounded, 10).unwrap().width, 30.0);
    assert_eq!(area(&bounded, 11).unwrap().width, 70.0);
    assert_eq!(area(&bounded, 13).unwrap().y, area(&bounded, 12).unwrap().y);
}

#[test]
fn parent_percentages_apply_once_before_padding() {
    let mut tree = Tree::new(Size::new(20.0, 10.0));
    let percent = 1032;
    let container = 1033;
    layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
        let mut outer = ui.layout(flex::row());
        let mut fit = outer
            .child()
            .key(Scope::ROOT, container)
            .item(flex::item().width(Sizing::Percent(0.5)).height(Sizing::Percent(0.5)))
            .layout(())
            .pad(1.0);
        fit.child()
            .key(Scope::ROOT, percent)
            .insert(BoxContent(Size::new(4.0, 2.0)));
    });
    assert_eq!(area(&tree, container), Some(Rect::new(0.0, 0.0, 10.0, 5.0)));
    assert_eq!(area(&tree, percent), Some(Rect::new(1.0, 1.0, 8.0, 3.0)));
}

#[test]
fn spanning_grid_sizes_spanning_items() {
    let mut tree = Tree::new(Size::new(100.0, 40.0));
    let wide = 1034;
    let layout = grid::new(3).gap(2.0);
    layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
        let mut grid = ui.layout(layout);
        grid.child()
            .key(Scope::ROOT, wide)
            .item(grid::item().column_span(2).height(12.0))
            .insert(BoxContent(Size::new(20.0, 10.0)));
        grid.child().insert(BoxContent(Size::uniform(10.0)));
    });
    assert_eq!(area(&tree, wide).unwrap().size(), Size::new(66.0, 12.0));
}

#[test]
fn grid_intrinsic_width_preserves_integer_spans() {
    let grid_id = 1035;
    let child = 1036;
    for (columns, start, span, width, total, x) in [(7, 2, 3, 1, 3, 1), (18, 9, 6, 25, 75, 38), (7, 0, 7, 57, 57, 0)] {
        let mut tree = Tree::new(Size::new(100, 20));
        layout_frame(&mut tree, &mut Cells, |ui: Ui<'_, Cells>| {
            let mut root = ui.layout(flex::column().align(Align::Start));
            let mut grid = root.child().key(Scope::ROOT, grid_id).layout(grid::new(columns));
            if start != 0 {
                grid.child()
                    .item(grid::item().column_span(start))
                    .insert(BoxContent(Size::new(0, 1)));
            }
            grid.child()
                .key(Scope::ROOT, child)
                .item(grid::item().column_span(span))
                .insert(BoxContent(Size::new(width, 1)));
        });
        assert_eq!(area(&tree, child), Some(Rect::new(x, 0, width, 1)));
        assert_eq!(area(&tree, grid_id).unwrap().size(), Size::new(total, 1));
    }
}

#[test]
fn spanning_grid_fills_available_cell() {
    let mut tree = Tree::new(Size::new(28, 4));
    let hole = 1037;
    layout_frame(&mut tree, &mut Cells, |ui: Ui<'_, Cells>| {
        let mut grid = ui.layout(grid::new(3));
        grid.child()
            .item(grid::item().row_span(2).column_span(2))
            .insert(BoxContent(Size::new(20, 2)));
        grid.child().insert(ResponsiveContent);
        grid.child().key(Scope::ROOT, hole).insert(ResponsiveContent);
    });
    assert_eq!(area(&tree, hole), Some(Rect::new(19, 2, 9, 2)));
}

#[test]
fn grid_preserves_an_animated_child_extent_with_a_larger_sibling() {
    let mut tree = Tree::new(Size::new(20, 10));
    let id = 1038;
    let mut render = |extent, time| {
        tree.build(&mut Cells, time, Input::None, |ui: Ui<'_, Cells>| {
            let mut grid = ui.layout(grid::new(2));
            grid.child()
                .key(Scope::ROOT, id)
                .ui()
                .motion(Motion::new(Tween::new(1.0, Easing::LINEAR)).height())
                .insert(BoxContent(Size::new(1, extent)));
            grid.child().insert(BoxContent(Size::new(1, extent)));
        });
        tree.layout(&mut Cells);
        area(&tree, id).unwrap().height
    };

    assert_eq!(render(1, Duration::ZERO), 1);
    assert_eq!(render(4, Duration::ZERO), 1);
    assert_eq!(render(4, Duration::from_millis(500)), 3);
    assert_eq!(render(4, Duration::from_secs(1)), 4);
}

#[test]
fn vertical_wrap_relayouts_in_one_frame() {
    let mut tree = Tree::new(Size::new(200.0, 100.0));
    let vwrap = 1041;
    for _ in 0..2 {
        layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
            let mut col = ui.layout(flex::column());
            col.child().insert(BoxContent(Size::new(10.0, 30.0)));
            let mut wrap = col
                .child()
                .key(Scope::ROOT, vwrap)
                .item(flex::item().height(Sizing::Grow))
                .layout(wrap::vertical());
            for _ in 0..4 {
                // container children have zero height in round 0 measure(X)
                let mut card = wrap.child().layout(flex::column());
                card.child().insert(BoxContent(Size::new(15.0, 30.0)));
            }
        });
        // 70px height fits 2 items of 30px per column -> 2 columns of 15px = 30px wide
        assert_eq!(area(&tree, vwrap), Some(Rect::new(0.0, 30.0, 30.0, 70.0)));
    }
}

#[test]
fn deep_nesting_and_nested_grids_stay_linear() {
    fn build_nested_grid(mut ui: Ui<'_, ()>, depth: usize) {
        if depth == 0 {
            ui.insert(BoxContent(Size::new(10.0, 10.0)));
            return;
        }
        let mut grid = ui.layout(grid::new(2));
        build_nested_grid(grid.child().ui(), depth - 1);
        grid.child().insert(BoxContent(Size::new(10.0, 20.0)));
    }

    let mut tree = Tree::new(Size::new(200.0, 200.0));
    layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| build_nested_grid(ui, 16));
    assert_eq!(tree.area(blit::Id::ROOT), Some(Rect::new(0.0, 0.0, 200.0, 200.0)));
}

#[derive(Clone, Copy)]
struct ShrinkContent<T>(Size<T>, Size<T>);

impl<C: Context<Scalar = T>, T: Scalar> Content<C> for ShrinkContent<T> {
    fn insert(self, ui: &mut Ui<'_, C>) {
        ui.intrinsic(Intrinsic::new(self.0, self.1));
    }
}

#[test]
fn flex_shrink_grow_and_clip_minimums() {
    // fit overflow shrinks widest first down to min and reserves space for trailing fixed items
    let mut tree = Tree::new(Size::new(300.0, 40.0));
    layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
        let mut row = ui.layout(flex::row());
        row.child()
            .key(Scope::ROOT, 1)
            .insert(ShrinkContent(Size::new(40.0, 10.0), Size::new(200.0, 10.0)));
        row.child()
            .key(Scope::ROOT, 2)
            .insert(ShrinkContent(Size::new(60.0, 10.0), Size::new(160.0, 10.0)));
        row.child()
            .key(Scope::ROOT, 3)
            .insert(BoxContent(Size::new(40.0, 10.0)));
        row.child()
            .key(Scope::ROOT, 4)
            .item(flex::item().width(60.0))
            .insert(());
    });
    assert_eq!(area(&tree, 1).unwrap().width, 100.0);
    assert_eq!(area(&tree, 2).unwrap().width, 100.0);
    assert_eq!(area(&tree, 3).unwrap().width, 40.0);
    assert_eq!(area(&tree, 4).unwrap().width, 60.0);

    // integer cells conserve the exact budget when shrinking
    let mut cells = Tree::new(Size::new(11, 2));
    layout_frame(&mut cells, &mut Cells, |ui: Ui<'_, Cells>| {
        let mut row = ui.layout(flex::row());
        row.child()
            .key(Scope::ROOT, 1)
            .insert(ShrinkContent(Size::new(0, 1), Size::new(10, 1)));
        row.child()
            .key(Scope::ROOT, 2)
            .insert(ShrinkContent(Size::new(0, 1), Size::new(10, 1)));
    });
    assert_eq!(area(&cells, 1).unwrap().width + area(&cells, 2).unwrap().width, 11);

    // grow splits by weight when spacious and floors at content min when tight
    for (width, expected) in [(300.0, (150.0, 150.0)), (80.0, (30.0, 50.0))] {
        tree.set_size(Size::new(width, 40.0));
        layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
            let mut row = ui.layout(flex::row());
            row.child()
                .key(Scope::ROOT, 1)
                .item(flex::item().width(Sizing::Grow))
                .insert(ShrinkContent(Size::new(20.0, 10.0), Size::new(20.0, 10.0)));
            row.child()
                .key(Scope::ROOT, 2)
                .item(flex::item().width(Sizing::Grow))
                .insert(ShrinkContent(Size::new(50.0, 10.0), Size::new(250.0, 10.0)));
        });
        assert_eq!((area(&tree, 1).unwrap().width, area(&tree, 2).unwrap().width), expected);
    }

    // clipped container drops content min to its padding so siblings stay onscreen
    tree.set_size(Size::new(200.0, 40.0));
    layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
        let mut row = ui.layout(flex::row());
        {
            let mut inner = row
                .child()
                .key(Scope::ROOT, 1)
                .item(flex::item().width(Sizing::Grow))
                .layout(flex::row());
            inner.clip();
            inner.child().insert(BoxContent(Size::new(180.0, 10.0)));
        }
        row.child()
            .key(Scope::ROOT, 2)
            .insert(BoxContent(Size::new(80.0, 10.0)));
    });
    assert_eq!(area(&tree, 1).unwrap().width, 120.0);
    assert_eq!(area(&tree, 2).unwrap().width, 80.0);
}

#[test]
fn center_layout() {
    let mut tree = Tree::new(Size::new(200.0, 100.0));
    layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
        let mut root = ui.layout(center::new());
        root.child()
            .key(Scope::ROOT, 1)
            .insert(BoxContent(Size::new(40.0, 20.0)));
        let mut constrained = root.child().key(Scope::ROOT, 2).ui();
        constrained.constrain(Constraints::tight(Size::new(60.0, 30.0)));
    });
    assert_eq!(area(&tree, 1), Some(Rect::new(80.0, 40.0, 40.0, 20.0)));
    assert_eq!(area(&tree, 2), Some(Rect::new(70.0, 35.0, 60.0, 30.0)));

    tree.set_size(Size::new(30.0, 20.0));
    layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
        let mut root = ui.layout(center::new());
        root.child().key(Scope::ROOT, 1).insert(ResponsiveContent);
    });
    assert_eq!(area(&tree, 1), Some(Rect::new(10.0, 9.5, 10.0, 1.0)));
}

#[test]
fn split_respects_pane_min_and_max_without_overlap() {
    let mut tree = Tree::new(Size::new(160.0, 100.0));
    let mut state = split::State::new();
    let mut run = |width, extent, a, b| {
        tree.set_size(Size::new(width, 100.0));
        state.extent = extent;
        let ids = layout_frame(&mut tree, &mut (), |ui: Ui<'_, ()>| {
            let mut parts = Split::new(&mut state).divider_extent(10.0).begin(ui);
            let first = parts.first().constrain(a).id();
            let div = parts.divider().ui.id();
            let second = parts.second().constrain(b).id();
            [first, div, second]
        });
        ids.map(|id| {
            let r = tree.area(id).unwrap();
            (r.x, r.width)
        })
    };

    let min100 = Constraints::new().min_width(100.0);
    let max = |w| Constraints::new().max_width(w);
    assert_eq!(
        run(160.0, None, min100, min100),
        [(0.0, 100.0), (100.0, 10.0), (110.0, 100.0)]
    );
    assert_eq!(
        run(310.0, Some(250.0), max(120.0), Constraints::new()),
        [(0.0, 120.0), (120.0, 10.0), (130.0, 180.0)]
    );
    assert_eq!(
        run(310.0, Some(100.0), Constraints::new(), max(80.0)),
        [(0.0, 220.0), (220.0, 10.0), (230.0, 80.0)]
    );
}

#[test]
fn resize_horizontal_drag_preserves_unwrapped_height() {
    let mut tree = crate::new_tree();
    let mut state = resize::State::new().width(120.0).height(40.0);
    let mut send = |input| {
        let id = crate::step(&mut tree, Duration::ZERO, input, |ui| {
            let mut root = ui.layout(flex::column());
            let ui = root.child().ui();
            let id = ui.id();
            let mut view = Resize::new(&mut state).grip_size(Size::uniform(10.0)).begin(ui);
            while view.next_grip().is_some() {}
            view.content().measure(|_, max| {
                let height = if max.width.unwrap_or(120.0) < 80.0 { 80.0 } else { 40.0 };
                Intrinsic::new(Size::new(20.0, height), Size::new(120.0, height))
            });
            id
        });
        tree.area(id).unwrap().size()
    };

    assert_eq!(send(Input::None), Size::new(120.0, 40.0));
    send(crate::pointer(None, TouchPhase::Down, 115.0, 20.0));
    send(crate::pointer(None, TouchPhase::Move, 55.0, 20.0));
    assert_eq!(
        send(crate::pointer(None, TouchPhase::Move, 50.0, 20.0)),
        Size::new(55.0, 80.0)
    );
    assert_eq!(
        send(crate::pointer(None, TouchPhase::Move, 115.0, 20.0)),
        Size::new(120.0, 40.0)
    );
}
