use blit::{Axis, Context, Fit, LayoutCx, Scalar};

/// centers children along both axes
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layout;

pub fn new() -> Layout {
    Layout
}

impl<C: Context> blit::Layout<C> for Layout {
    type Item = ();

    fn fit(&self, cx: &mut LayoutCx<'_, C, ()>, axis: Axis) -> Fit<C::Scalar> {
        let mut extent = Fit::ZERO;
        for child in cx.children() {
            extent = extent.max(cx.fit(child, axis));
        }
        extent
    }

    fn distribute(&self, cx: &mut LayoutCx<'_, C, ()>, axis: Axis, extent: C::Scalar) {
        for child in cx.children() {
            let fit = cx.fit(child, axis);
            let actual = cx.set_extent(child, fit.natural.min(extent).max(fit.min));
            let offset = C::Scalar::ZERO.lerp((extent - actual).max(C::Scalar::ZERO), 0.5);
            cx.set_offset(child, offset);
        }
    }
}
