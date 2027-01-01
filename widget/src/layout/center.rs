use blit::{Axis, Context, Intrinsic, LayoutCx, Scalar};

/// centers children along both axes
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layout;

pub fn new() -> Layout {
    Layout
}

impl<C: Context> blit::Layout<C> for Layout {
    type Item = ();

    fn measure(&self, cx: &mut LayoutCx<'_, C, ()>, axis: Axis) -> Intrinsic<C::Scalar> {
        let mut extent = Intrinsic::ZERO;
        for child in cx.children() {
            extent = extent.max(cx.intrinsic(child, axis));
        }
        extent
    }

    fn distribute(&self, cx: &mut LayoutCx<'_, C, ()>, axis: Axis, extent: C::Scalar) {
        for child in cx.children() {
            let intrinsic = cx.intrinsic(child, axis);
            let actual = cx.set_extent(child, intrinsic.natural.min(extent).max(intrinsic.min));
            let offset = C::Scalar::ZERO.lerp((extent - actual).max(C::Scalar::ZERO), 0.5);
            cx.set_offset(child, offset);
        }
    }
}
