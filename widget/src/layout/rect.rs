use blit::{Axis, Context, Fit, LayoutCx, Rect, Scalar};

/// places children in exact supplied local rectangles
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layout;

pub fn new() -> Layout {
    Layout
}

impl<C: Context> blit::Layout<C> for Layout {
    type Item = Rect<C::Scalar>;

    fn fit(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis) -> Fit<C::Scalar> {
        let mut natural = C::Scalar::ZERO;
        for child in cx.children() {
            let rect = *cx.item(child);
            let origin = match axis {
                Axis::Horizontal => rect.x,
                Axis::Vertical => rect.y,
            };
            let extent = axis.extent(rect.size()).max(C::Scalar::ZERO);
            let extent = cx
                .limits(child, axis)
                .map_or(extent, |(min, max)| extent.clamp(min, max));
            natural = natural.max(origin + extent);
        }
        Fit::exact(natural)
    }

    fn distribute(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis, _extent: C::Scalar) {
        for child in cx.children() {
            let rect = *cx.item(child);
            let origin = match axis {
                Axis::Horizontal => rect.x,
                Axis::Vertical => rect.y,
            };
            cx.set_extent(child, axis.extent(rect.size()).max(C::Scalar::ZERO));
            cx.set_offset(child, origin);
        }
    }
}
