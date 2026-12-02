use blit::{
    Axis, LayoutCx, Scalar, Scope, Ui,
    state::{NoLayout, Open},
};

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

/// what a divider builder needs to draw itself
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitDivider {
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
    pub fn begin<'a, C, S>(self, mut ui: Ui<'a, C, S>) -> SplitFirst<'a, C>
    where
        C: Context<Scalar = T>,
        S: NoLayout,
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
        SplitFirst(SplitSeparator {
            panes,
            scope,
            divider: SplitDivider {
                axis,
                hovered: press.hovered,
                active: press.active || drag.active,
            },
        })
    }
}

#[must_use]
pub struct SplitFirst<'a, C: Context>(SplitSeparator<'a, C>);

impl<'a, C: Context> SplitFirst<'a, C> {
    pub fn first(mut self, first: impl FnOnce(Ui<'_, C>)) -> SplitSeparator<'a, C> {
        self.0.panes.child_in(self.0.scope, FIRST).build(first);
        self.0
    }
}

#[must_use]
pub struct SplitSeparator<'a, C: Context> {
    panes: Ui<'a, C, Open<Layout<C::Scalar>>>,
    scope: Scope,
    divider: SplitDivider,
}

impl<'a, C: Context> SplitSeparator<'a, C> {
    pub fn divider(mut self, divider: impl FnOnce(Ui<'_, C>, SplitDivider)) -> SplitSecond<'a, C> {
        let state = self.divider;
        self.panes
            .child_in(self.scope, DIVIDER)
            .build(|ui: Ui<'_, C>| divider(ui, state));
        SplitSecond { panes: self.panes }
    }
}

#[must_use]
pub struct SplitSecond<'a, C: Context> {
    panes: Ui<'a, C, Open<Layout<C::Scalar>>>,
}

impl<C: Context> SplitSecond<'_, C> {
    pub fn second(mut self, second: impl FnOnce(Ui<'_, C>)) {
        self.panes.child().build(second);
    }
}

const FIRST: u8 = 0;
const DIVIDER: u8 = 1;

#[derive(Clone, Copy)]
struct Layout<T> {
    axis: Axis,
    divider_extent: T,
    extent: Option<T>,
    minimum_first: T,
    minimum_second: T,
}

impl<C: Context<Scalar = T>, T: Scalar> blit::Layout<C> for Layout<T> {
    type Item = ();

    fn fit(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis) -> blit::Fit<T> {
        let mut children = cx.children();
        let (first, _, second) = (children.next(), children.next(), children.next());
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
        for (child, (size, offset)) in cx.children().zip([
            (first_extent, T::ZERO),
            (divider_extent, first_extent),
            (available - first_extent, first_extent + divider_extent),
        ]) {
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
