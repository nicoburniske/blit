use blit::{Axis, Container, LayoutCx, Scalar, Scope, Ui};

use crate::{Context, interact};

blit::builder! {
    pub struct Split<'a, T: Scalar> {
        new(state: &'a mut SplitState<T>),
        axis: Axis = Axis::Horizontal,
        divider_extent: T = T::from_f32(1.0),
        minimum_first: T = T::ZERO,
        minimum_second: T = T::ZERO,
    }
}

/// divider node handle and interaction state
#[must_use]
pub struct SplitDivider<'a, C: Context> {
    pub ui: Ui<'a, C>,
    pub axis: Axis,
    pub hovered: bool,
    /// pressed or being dragged
    pub active: bool,
}

blit::builder! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct SplitState<T> {
        new(),
        #[into]
        extent: Option<T> = None,
    }
}

impl<T: Scalar> Split<'_, T> {
    pub fn begin<'a, C>(self, mut ui: Ui<'a, C>) -> SplitParts<'a, C>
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
            divider_extent: self.divider_extent,
            extent: state.extent,
            minimum_first: self.minimum_first,
            minimum_second: self.minimum_second,
        });
        SplitParts {
            panes,
            scope,
            axis,
            hovered: press.hovered,
            active: press.active || drag.active,
        }
    }
}

#[must_use]
pub struct SplitParts<'a, C: Context> {
    panes: Container<'a, C, Layout<C::Scalar>>,
    scope: Scope,
    axis: Axis,
    hovered: bool,
    active: bool,
}

impl<'a, C: Context> SplitParts<'a, C> {
    pub fn divider(&mut self) -> SplitDivider<'_, C> {
        SplitDivider {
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
    minimum_first: T,
    minimum_second: T,
}

impl<C: Context<Scalar = T>, T: Scalar> blit::Layout<C> for Layout<T> {
    type Item = Item;

    fn fit(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis) -> blit::Fit<T> {
        let mut first = None;
        let mut second = None;
        for child in cx.children() {
            match *cx.item(child) {
                Item::First => first = Some(child),
                Item::Divider => {}
                Item::Second => second = Some(child),
            }
        }
        if axis == self.axis {
            let divider = self.divider_extent.max(T::ZERO);
            let minimum = self
                .minimum_first
                .max(T::ZERO)
                .endpoint(divider)
                .endpoint(self.minimum_second.max(T::ZERO));
            let natural = first
                .map_or(T::ZERO, |c| cx.fit(c, axis).natural)
                .endpoint(divider)
                .endpoint(second.map_or(T::ZERO, |c| cx.fit(c, axis).natural));
            blit::Fit::new(minimum, minimum.max(natural))
        } else {
            [first, second]
                .into_iter()
                .flatten()
                .fold(blit::Fit::ZERO, |cross, child| cross.max(cx.fit(child, axis)))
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
        let divider_extent = self.divider_extent.max(T::ZERO).min(extent);
        let available = (extent - divider_extent).max(T::ZERO);
        let first_extent = self.first_extent(available);
        for child in cx.children() {
            let (size, offset) = match *cx.item(child) {
                Item::First => (first_extent, T::ZERO),
                Item::Divider => (divider_extent, first_extent),
                Item::Second => (available - first_extent, first_extent + divider_extent),
            };
            cx.set_extent(child, size);
            cx.set_offset(child, offset);
        }
    }
}

impl<T: Scalar> Layout<T> {
    fn first_extent(&self, available: T) -> T {
        let minimum_first = self.minimum_first.max(T::ZERO);
        let minimum_second = self.minimum_second.max(T::ZERO);
        let desired = self
            .extent
            .unwrap_or_else(|| T::from_f32(available.to_f32() * 0.5))
            .max(T::ZERO);
        if minimum_first <= available - minimum_second {
            desired.clamp(minimum_first, available - minimum_second)
        } else {
            T::from_f32(
                available.to_f32() * minimum_first.to_f32() / (minimum_first.to_f32() + minimum_second.to_f32()),
            )
        }
        .min(available)
    }
}
