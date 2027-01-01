use blit::{Axis, Container, Context, LayoutCx, Scalar, Scope, Ui};

use crate::interact;

blit::builder! {
    pub struct Split<'a, T: Scalar> {
        new(state: &'a mut State<T>),
        axis: Axis = Axis::Horizontal,
        divider_extent: T = T::from_f32(1.0),
    }
}

/// divider node handle and interaction state
#[must_use]
pub struct Divider<'a, C: Context> {
    pub ui: Ui<'a, C>,
    pub axis: Axis,
    pub hovered: bool,
    /// pressed or being dragged
    pub active: bool,
}

blit::builder! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct State<T> {
        new(),
        #[into]
        extent: Option<T> = None,
    }
}

impl<T: Scalar> Split<'_, T> {
    pub fn begin<C>(self, mut ui: Ui<'_, C>) -> Parts<'_, C>
    where
        C: Context<Scalar = T>,
    {
        let state = self.state;
        let axis = self.axis;
        let scope = ui.scope();
        let divider_id = ui.resolve(scope, DIVIDER);
        let (press, drag) = {
            let mut part = ui.node(divider_id);
            (part.interact(interact::press()), part.interact(interact::drag()))
        };
        let first_id = ui.resolve(scope, FIRST);
        let measured = ui.node(first_id).area().map(|area| axis.extent(area.size()));
        let delta = match axis {
            Axis::Horizontal => drag.delta.x,
            Axis::Vertical => drag.delta.y,
        };
        if delta != T::ZERO {
            let base = measured.or(state.extent).unwrap_or(T::ZERO);
            state.extent = Some((base + delta).max(T::ZERO));
        }
        let panes = ui.layout(Layout {
            axis,
            divider_extent: self.divider_extent.max(T::ZERO),
            extent: state.extent,
        });
        Parts {
            panes,
            scope,
            axis,
            hovered: press.hovered,
            active: press.active || drag.active,
        }
    }
}

#[must_use]
pub struct Parts<'a, C: Context> {
    panes: Container<'a, C, Layout<C::Scalar>>,
    scope: Scope,
    axis: Axis,
    hovered: bool,
    active: bool,
}

impl<'a, C: Context> Parts<'a, C> {
    pub fn divider(&mut self) -> Divider<'_, C> {
        Divider {
            ui: self.panes.child().key(self.scope, DIVIDER).item(Item::Divider).ui(),
            axis: self.axis,
            hovered: self.hovered,
            active: self.active,
        }
    }

    pub fn first(&mut self) -> Ui<'_, C> {
        self.panes.child().key(self.scope, FIRST).item(Item::First).ui()
    }

    pub fn second(self) -> Ui<'a, C> {
        self.panes.into_child().item(Item::Second).ui()
    }
}

const FIRST: u8 = 0;
const DIVIDER: u8 = 1;

#[derive(Clone, Copy, Default)]
enum Item {
    #[default]
    First,
    Divider,
    Second,
}

#[derive(Clone, Copy)]
struct Layout<T> {
    axis: Axis,
    divider_extent: T,
    extent: Option<T>,
}

impl<C: Context<Scalar = T>, T: Scalar> blit::Layout<C> for Layout<T> {
    type Item = Item;

    fn measure(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis) -> blit::Intrinsic<T> {
        let [first, _, second] = parts(cx);
        if axis == self.axis {
            let first = first.map_or(blit::Intrinsic::ZERO, |c| cx.intrinsic(c, axis));
            let second = second.map_or(blit::Intrinsic::ZERO, |c| cx.intrinsic(c, axis));
            blit::Intrinsic::new(
                first.min.endpoint(self.divider_extent).endpoint(second.min),
                first.natural.endpoint(self.divider_extent).endpoint(second.natural),
            )
        } else {
            [first, second]
                .into_iter()
                .flatten()
                .fold(blit::Intrinsic::ZERO, |cross, child| {
                    cross.max(cx.intrinsic(child, axis))
                })
        }
    }

    fn distribute(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis, extent: T) {
        if axis != self.axis {
            for child in cx.children() {
                cx.set_extent(child, extent);
                cx.set_offset(child, T::ZERO);
            }
            return;
        }
        assert!(extent.is_finite(), "split needs a finite main axis budget");
        let [first, divider, second] = parts(cx);
        let divider_extent = self.divider_extent.min(extent);
        let available = extent - divider_extent;
        let min_first = first.map_or(T::ZERO, |c| cx.intrinsic(c, axis).min);
        let min_second = second.map_or(T::ZERO, |c| cx.intrinsic(c, axis).min);
        let max_second = second.map_or(T::UNBOUNDED, |c| cx.constraints(c, axis).1);
        let desired = self.extent.unwrap_or_else(|| T::from_f32(available.to_f32() * 0.5));
        let first_extent = desired
            .max(available - max_second)
            .min(available - min_second)
            .max(min_first);
        let first_extent = first.map_or(first_extent, |c| {
            cx.set_offset(c, T::ZERO);
            cx.set_extent(c, first_extent)
        });
        if let Some(c) = divider {
            cx.set_offset(c, first_extent);
            cx.set_extent(c, divider_extent);
        }
        if let Some(c) = second {
            cx.set_offset(c, first_extent + divider_extent);
            cx.set_extent(c, (available - first_extent).max(min_second));
        }
    }
}

fn parts<C: Context>(cx: &LayoutCx<'_, C, Item>) -> [Option<blit::NodeId>; 3] {
    let mut parts = [None; 3];
    for child in cx.children() {
        parts[*cx.item(child) as usize] = Some(child);
    }
    parts
}
