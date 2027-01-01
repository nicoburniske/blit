use blit::{Axis, Context, Intrinsic, LayoutCx, Scalar};

use super::{Align, Justify, Sizing, justify_offset, percent_share};

blit::builder! {
    /// lays out children in a row or column
    ///
    /// fixed, percent and fit children are sized first, then grow children share what is left
    /// when fit children overflow, the widest shrink first down to their minimum extent
    /// unbounded main axis grow uses natural content sizes
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Layout<T: Scalar> {
        new(axis: Axis),
        gap: T = T::ZERO,
        align: Align = Align::Start,
        justify: Justify = Justify::Start,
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

pub fn new<T: Scalar>(axis: Axis) -> Layout<T> {
    Layout::new(axis)
}

pub fn row<T: Scalar>() -> Layout<T> {
    new(Axis::Horizontal)
}

pub fn column<T: Scalar>() -> Layout<T> {
    new(Axis::Vertical)
}

pub fn item<T: Scalar>() -> Item<T> {
    Item::new()
}

impl<C: Context<Scalar = T>, T: Scalar> blit::Layout<C> for Layout<T> {
    type Item = Item<T>;

    fn measure(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis) -> Intrinsic<T> {
        let mut extent = Intrinsic::ZERO;
        let mut count = 0usize;
        for child in cx.children() {
            let item = cx.item(child);
            let sizing = self.resolve(cx, child, item, axis);
            let child_intrinsic = match sizing {
                Sizing::Fixed(v) => Intrinsic::exact(v.max(T::ZERO)),
                Sizing::Percent(_) => Intrinsic::ZERO,
                Sizing::Fit { .. } | Sizing::Grow { .. } => {
                    let intrinsic = cx.intrinsic(child, axis);
                    Intrinsic::new(sizing.clamp(intrinsic.min), sizing.clamp(intrinsic.natural))
                }
            };
            if axis == self.axis {
                extent += child_intrinsic;
            } else {
                extent = extent.max(child_intrinsic);
            }
            count += 1;
        }
        if axis == self.axis && count > 1 {
            extent += Intrinsic::exact(self.gap.max(T::ZERO).repeat(count - 1));
        }
        extent
    }

    fn distribute(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis, extent: T) {
        if axis != self.axis {
            for child in cx.children() {
                let item = cx.item(child);
                let sizing = self.resolve(cx, child, item, axis);
                let assigned = match (sizing, self.align) {
                    (Sizing::Fixed(v), _) => v.max(T::ZERO),
                    (Sizing::Percent(p), _) => percent_share(extent, p, &mut 0.0),
                    (Sizing::Grow { .. }, _) | (Sizing::Fit { .. }, Align::Stretch) => {
                        sizing.clamp(extent).max(sizing.clamp(cx.intrinsic(child, axis).min))
                    }
                    (Sizing::Fit { .. }, _) => {
                        let intrinsic = cx.intrinsic(child, axis);
                        sizing
                            .clamp(intrinsic.natural)
                            .min(extent)
                            .max(sizing.clamp(intrinsic.min))
                    }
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
        let mut fixed_used = T::ZERO;
        let mut percent_sum = 0.0f32;
        let mut fit_min = T::ZERO;
        let mut fit_natural = T::ZERO;
        let mut grow_min = T::ZERO;
        let mut weights = 0.0f32;
        let mut max_min_ratio = 0.0f32;
        let mut min_max_ratio = f32::INFINITY;
        let mut any_grow_locked = false;
        for child in cx.children() {
            count += 1;
            let item = cx.item(child);
            let sizing = self.resolve(cx, child, item, self.axis);
            match sizing {
                Sizing::Fixed(v) => fixed_used += v.max(T::ZERO),
                Sizing::Percent(p) => {
                    assert!((0.0..=1.0).contains(&p));
                    percent_sum += p;
                }
                Sizing::Fit { .. } => {
                    let intrinsic = cx.intrinsic(child, self.axis);
                    fit_min += sizing.clamp(intrinsic.min);
                    fit_natural += sizing.clamp(intrinsic.natural);
                }
                Sizing::Grow { min, max } => {
                    assert!(
                        item.weight.is_finite() && item.weight > 0.0,
                        "flex weight must be finite and positive"
                    );
                    let item_min = min.max(T::ZERO);
                    assert!(item_min.is_finite(), "flex minimum must be finite");
                    let min = sizing.clamp(cx.intrinsic(child, self.axis).min);
                    let max = max.max(item_min);
                    grows += 1;
                    grow_min += min;
                    if max > min {
                        weights += item.weight;
                        max_min_ratio = max_min_ratio.max(min.to_f32() / item.weight);
                        if max.is_finite() {
                            min_max_ratio = min_max_ratio.min(max.to_f32() / item.weight);
                        }
                    } else {
                        any_grow_locked = true;
                    }
                }
            }
        }
        if count == 0 {
            return;
        }

        let gaps = gap.repeat(count - 1);
        let pool = if extent.is_finite() {
            (extent - gaps).max(T::ZERO)
        } else {
            T::UNBOUNDED
        };
        let percent_used = if pool.is_finite() && percent_sum > 0.0 {
            T::from_f32(pool.to_f32() * percent_sum)
        } else {
            T::ZERO
        };
        let fit_budget = if pool.is_finite() {
            (pool - fixed_used - percent_used - grow_min).max(T::ZERO)
        } else {
            T::UNBOUNDED
        };

        // shrink cap for overflowing fit children, largest first down to each child's minimum
        let shrink_cap = if fit_natural <= fit_budget {
            None
        } else if fit_budget <= fit_min {
            Some(0.0f32)
        } else {
            let mut events = cx.scratch().alloc(count * 2);
            for child in cx.children() {
                let sizing = self.resolve(cx, child, cx.item(child), self.axis);
                if let Sizing::Fit { .. } = sizing {
                    let intrinsic = cx.intrinsic(child, self.axis);
                    let (min, natural) = (sizing.clamp(intrinsic.min), sizing.clamp(intrinsic.natural));
                    if natural > min {
                        events.push((-natural.to_f32(), 1.0));
                        events.push((-min.to_f32(), -1.0));
                    }
                }
            }
            Some(-water_level(&mut events, (fit_natural - fit_budget).to_f32()))
        };

        let mut non_grow_used = T::ZERO;
        let place_non_grow = (grows == 0 || !extent.is_finite()) && self.justify == Justify::Start;
        if grows < count || !extent.is_finite() {
            let mut percentages = 0.0;
            let mut shrink_rem = 0.0;
            let mut cursor = T::ZERO;
            for child in cx.children() {
                let item = cx.item(child);
                let sizing = self.resolve(cx, child, item, self.axis);
                let assigned = match sizing {
                    Sizing::Grow { .. } if extent.is_finite() => continue,
                    Sizing::Grow { .. } => sizing.clamp(cx.intrinsic(child, self.axis).natural),
                    Sizing::Fixed(v) => v.max(T::ZERO),
                    Sizing::Percent(p) => percent_share(pool, p, &mut percentages),
                    Sizing::Fit { .. } => {
                        let intrinsic = cx.intrinsic(child, self.axis);
                        let min = sizing.clamp(intrinsic.min);
                        let natural = sizing.clamp(intrinsic.natural);
                        match shrink_cap {
                            None => natural,
                            Some(cap) if natural.to_f32() <= cap => natural,
                            Some(cap) if min.to_f32() >= cap => min,
                            Some(cap) => T::allocate(&mut shrink_rem, cap).clamp(min, natural),
                        }
                    }
                };
                let actual = cx.set_extent(child, assigned);
                non_grow_used += actual;
                if place_non_grow {
                    cx.set_offset(child, cursor);
                    cursor += actual + gap;
                }
            }
            if place_non_grow {
                return;
            }
        }

        if grows != 0 && extent.is_finite() {
            let grow_budget = (pool - non_grow_used).max(T::ZERO);
            let unit = if grow_budget <= grow_min || weights <= 0.0 {
                0.0
            } else {
                let unconstrained = grow_budget.to_f32() / weights;
                if !any_grow_locked && max_min_ratio <= unconstrained && unconstrained <= min_max_ratio {
                    unconstrained
                } else {
                    let mut events = cx.scratch().alloc(grows * 2);
                    for child in cx.children() {
                        let item = cx.item(child);
                        let sizing = self.resolve(cx, child, item, self.axis);
                        if let Sizing::Grow { max, .. } = sizing {
                            let min = sizing.clamp(cx.intrinsic(child, self.axis).min);
                            let max = max.max(min);
                            if max > min {
                                events.push((min.to_f32() / item.weight, item.weight));
                                if max.is_finite() {
                                    events.push((max.to_f32() / item.weight, -item.weight));
                                }
                            }
                        }
                    }
                    water_level(&mut events, (grow_budget - grow_min).to_f32())
                }
            };

            let mut allocation = 0.0;
            let place_inline = grows == count && self.justify == Justify::Start;
            let mut cursor = T::ZERO;
            for child in cx.children() {
                let item = cx.item(child);
                let sizing = self.resolve(cx, child, item, self.axis);
                let Sizing::Grow { max, .. } = sizing else {
                    continue;
                };
                let min = sizing.clamp(cx.intrinsic(child, self.axis).min);
                let max = max.max(min);
                let target = unit * item.weight;
                let main = if min >= max || target <= min.to_f32() {
                    min
                } else if max.is_finite() && target >= max.to_f32() {
                    max
                } else {
                    T::allocate(&mut allocation, target).clamp(min, max)
                };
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

        let (offset, mut spacing, extra_gap) = if self.justify == Justify::Start {
            (T::ZERO, 0.0, 0.0)
        } else {
            let mut used = T::ZERO;
            for child in cx.children() {
                used += self.axis.extent(cx.size(child));
            }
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
    #[inline(always)]
    fn resolve<C: Context<Scalar = T>>(
        &self,
        cx: &LayoutCx<'_, C, Item<T>>,
        child: blit::NodeId,
        item: &Item<T>,
        axis: Axis,
    ) -> Sizing<T> {
        let sizing = item.sizing(axis);
        sizing.constrain(cx.constraints(child, axis))
    }
}

fn water_level(events: &mut [(f32, f32)], mut budget: f32) -> f32 {
    events.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut active = 0.0f32;
    let mut prev = events[0].0;
    for &(coord, slope) in events.iter() {
        let span = coord - prev;
        if active > 0.0 && span > 0.0 {
            let area = span * active;
            if area >= budget {
                return prev + budget / active;
            }
            budget -= area;
        }
        prev = coord;
        active = (active + slope).max(0.0);
    }
    if active > 0.0 { prev + budget / active } else { prev }
}
