use blit::{Axis, Context, LayoutCx, Scalar};

use super::{Align, Justify, Sizing, justify_offset, percent_share};

blit::builder! {
    /// lays out children in a row or column
    ///
    /// fixed and fit children are sized first, then grow children share what is left
    /// unbounded main axis grow uses natural content sizes
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Layout<T: Scalar> {
        new(axis: Axis),
        gap: T = T::ZERO,
        align: Align = Align::Start,
        justify: Justify = Justify::Start,
        overflow: bool = false,
    }
}

blit::builder! {
    /// sizing overrides and growth weight for a flex child
    ///
    /// exact local dimensions take precedence over item sizing
    /// weight only affects how grow children share leftover space
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Item<T: Scalar> {
        new(),
        #[into]
        width: Sizing<T> = Sizing::fit(),
        #[into]
        height: Sizing<T> = Sizing::fit(),
        weight: f32 = 1.0,
    }
}

impl<T: Scalar> Item<T> {
    pub fn grow(mut self) -> Self {
        self.width = Sizing::grow();
        self.height = Sizing::grow();
        self
    }
    pub fn sizing(&self, axis: Axis) -> Sizing<T> {
        match axis {
            Axis::Horizontal => self.width,
            Axis::Vertical => self.height,
        }
    }
}

pub fn layout<T: Scalar>(axis: Axis) -> Layout<T> {
    Layout::new(axis)
}

pub fn row<T: Scalar>() -> Layout<T> {
    layout(Axis::Horizontal)
}

pub fn column<T: Scalar>() -> Layout<T> {
    layout(Axis::Vertical)
}

pub fn item<T: Scalar>() -> Item<T> {
    Item::new()
}

impl<C: Context<Scalar = T>, T: Scalar> blit::Layout<C> for Layout<T> {
    type Item = Item<T>;

    fn fit(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis) -> T {
        let mut extent = T::ZERO;
        let mut count = 0usize;
        for child in cx.children() {
            let item = cx.item(child);
            let sizing = self.resolve(cx, child, item, axis);
            let child_fit = match sizing {
                Sizing::Fixed(v) => v.max(T::ZERO),
                Sizing::Percent(_) => T::ZERO,
                Sizing::Fit { .. } | Sizing::Grow { .. } => sizing.clamp(cx.fit(child, axis)),
            };
            if axis == self.axis {
                extent += child_fit;
            } else {
                extent = extent.max(child_fit);
            }
            count += 1;
        }
        if axis == self.axis && count > 1 {
            extent += self.gap.max(T::ZERO).repeat(count - 1);
        }
        extent
    }

    fn distribute(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis, extent: T) {
        if axis != self.axis {
            for child in cx.children() {
                let item = cx.item(child);
                let sizing = self.resolve(cx, child, item, axis);
                let assigned = match sizing {
                    Sizing::Fixed(v) => v.max(T::ZERO),
                    Sizing::Percent(p) => percent_share(extent, p, &mut 0.0),
                    Sizing::Grow { .. } => sizing.clamp(extent),
                    Sizing::Fit { .. } if self.align == Align::Stretch => sizing.clamp(extent),
                    Sizing::Fit { .. } => sizing.clamp(cx.fit(child, axis).min(extent)),
                };
                let child_cross = cx.set_extent(child, assigned);
                let offset = match self.align {
                    Align::Start | Align::Stretch => T::ZERO,
                    Align::Center => T::ZERO.lerp((extent - child_cross).max(T::ZERO), 0.5),
                    Align::End => (extent - child_cross).max(T::ZERO),
                };
                cx.set_offset(child, offset);
            }
            return;
        }

        let gap = self.gap.max(T::ZERO);
        let mut count = 0usize;
        let mut grows = 0usize;
        let mut minimums = T::ZERO;
        let mut weights = 0.0;
        let mut caps = cx.scratch().alloc(0);
        // when gap is zero and no grow child has a minimum, non-grow children can be sized in one pass
        let mut fast = gap == T::ZERO && extent.is_finite();
        let mut remaining = extent;
        let mut percentages = 0.0;
        let mut cursor = T::ZERO;
        let mut positioned = fast && self.justify == Justify::Start;
        for child in cx.children() {
            count += 1;
            let item = cx.item(child);
            let sizing = self.resolve(cx, child, item, self.axis);
            match sizing {
                Sizing::Grow { min, max } => {
                    assert!(
                        item.weight.is_finite() && item.weight > 0.0,
                        "flex weight must be finite and positive"
                    );
                    let min = min.max(T::ZERO);
                    assert!(min.is_finite(), "flex minimum must be finite");
                    grows += 1;
                    minimums += min;
                    positioned = false;
                    if min > T::ZERO {
                        fast = false;
                    }
                    if max > min {
                        weights += item.weight;
                        if extent.is_finite() && max.is_finite() {
                            let capacity = max - min;
                            caps.push((capacity.to_f32() / item.weight, capacity, item.weight));
                        }
                    }
                }
                _ if fast => {
                    let assigned = match sizing {
                        Sizing::Fixed(v) => v.max(T::ZERO),
                        Sizing::Percent(p) => percent_share(extent, p, &mut percentages),
                        Sizing::Fit { .. } => {
                            let budget = if self.overflow { T::UNBOUNDED } else { remaining };
                            sizing.clamp(cx.fit(child, self.axis).min(budget))
                        }
                        Sizing::Grow { .. } => unreachable!(),
                    };
                    let actual = cx.set_extent(child, assigned);
                    if positioned {
                        cx.set_offset(child, cursor);
                        cursor += actual;
                    }
                    remaining = (remaining - actual).max(T::ZERO);
                }
                _ => {}
            }
        }
        if count == 0 {
            return;
        }

        if !fast {
            let gaps = gap.repeat(count.saturating_sub(1));
            let pool = if extent.is_finite() {
                (extent - gaps).max(T::ZERO)
            } else {
                T::UNBOUNDED
            };
            remaining = if pool.is_finite() {
                (pool - minimums).max(T::ZERO)
            } else {
                T::UNBOUNDED
            };
            if grows < count || !extent.is_finite() {
                let mut percentages = 0.0;
                for child in cx.children() {
                    let item = cx.item(child);
                    let sizing = self.resolve(cx, child, item, self.axis);
                    let assigned = match sizing {
                        Sizing::Grow { .. } if extent.is_finite() => continue,
                        Sizing::Grow { .. } => {
                            cx.set_extent(child, sizing.clamp(cx.fit(child, self.axis)));
                            continue;
                        }
                        Sizing::Fixed(v) => v.max(T::ZERO),
                        Sizing::Percent(p) => percent_share(pool, p, &mut percentages),
                        Sizing::Fit { .. } => {
                            let budget = if self.overflow { T::UNBOUNDED } else { remaining };
                            sizing.clamp(cx.fit(child, self.axis).min(budget))
                        }
                    };
                    let actual = cx.set_extent(child, assigned);
                    if remaining.is_finite() {
                        remaining = (remaining - actual).max(T::ZERO);
                    }
                }
            }
        }

        if grows != 0 && extent.is_finite() {
            let unit = Self::grow_unit(&mut caps, remaining, weights);
            let mut allocation = 0.0;
            let place_inline = grows == count && self.justify == Justify::Start;
            let mut cursor = T::ZERO;
            for child in cx.children() {
                let item = cx.item(child);
                let Sizing::Grow { min, max } = self.resolve(cx, child, item, self.axis) else {
                    continue;
                };
                let min = min.max(T::ZERO);
                let capacity = if max == T::UNBOUNDED {
                    f32::INFINITY
                } else {
                    (max.max(min) - min).to_f32()
                };
                let main = min + T::allocate(&mut allocation, (unit * item.weight).min(capacity));
                let actual = cx.set_extent(child, main);
                if place_inline {
                    cx.set_offset(child, cursor);
                    cursor += actual + gap;
                }
            }
            if place_inline {
                return;
            }
        }

        if positioned {
            return;
        }

        let (offset, mut spacing, extra_gap) = if self.justify == Justify::Start {
            (T::ZERO, 0.0, 0.0)
        } else {
            let mut used = T::ZERO;
            for child in cx.children() {
                used += self.axis.extent(cx.size(child));
            }
            let gaps = gap.repeat(count.saturating_sub(1));
            justify_offset(self.justify, (extent - used - gaps).max(T::ZERO), count)
        };
        let mut cursor = offset;
        for child in cx.children() {
            cx.set_offset(child, cursor + T::from_f32(spacing));
            cursor += self.axis.extent(cx.size(child)) + gap;
            spacing += extra_gap;
        }
    }
}

impl<T: Scalar> Layout<T> {
    fn grow_unit(caps: &mut [(f32, T, f32)], mut remaining: T, mut weights: f32) -> f32 {
        caps.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut unit = if weights > 0.0 {
            remaining.to_f32() / weights
        } else {
            0.0
        };
        for &(limit, capacity, weight) in caps.iter() {
            if limit >= unit {
                break;
            }
            remaining = (remaining - capacity).max(T::ZERO);
            weights = (weights - weight).max(0.0);
            unit = if weights > 0.0 {
                remaining.to_f32() / weights
            } else {
                f32::INFINITY
            };
        }
        unit
    }

    #[inline(always)]
    fn resolve<C: Context<Scalar = T>>(
        &self,
        cx: &LayoutCx<'_, C, Item<T>>,
        child: blit::NodeId,
        item: &Item<T>,
        axis: Axis,
    ) -> Sizing<T> {
        cx.fixed_extent(child, axis).map_or(item.sizing(axis), Sizing::Fixed)
    }
}
