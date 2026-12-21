use blit::{Axis, Context, InteractCx, Phase, Point, builder};

builder! {
    /// wheel and trackpad scrolling, keeping continuous sequences until they end
    ///
    /// with an `axis`, takes only scrolling that starts mostly along it, leaving the rest to ancestors
    #[derive(Clone, Copy, Debug)]
    pub struct Interact {
        new(),
        #[into]
        axis: Option<Axis> = None,
    }
}

/// the response of [`Interact`]
///
/// `activated` implies `active` unless `deactivated`, and `released` implies `deactivated`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Response {
    /// this widget holds a continuous trackpad sequence
    pub active: bool,
    pub activated: bool,
    pub deactivated: bool,
    /// the held sequence ended by lifting rather than being cancelled
    pub released: bool,
    /// scrolling during this update
    pub delta: Point<f32>,
    /// trackpad scrolling rather than wheel steps
    pub continuous: bool,
}

impl<C: Context> blit::Interact<C> for Interact {
    /// holding a continuous sequence
    type State = bool;
    type Response = Response;

    fn update(&self, active: &mut bool, cx: &mut InteractCx<'_, C::Scalar>) -> Response {
        let held = *active;
        let Some(event) = cx.scroll() else {
            return Response {
                active: held,
                continuous: held,
                ..Response::default()
            };
        };
        let Point { x, y } = event.delta;
        // a held sequence stays whatever its direction, so only one not yet held waits for a direction
        if !held
            && ((x == 0.0 && y == 0.0)
                || self
                    .axis
                    .is_some_and(|axis| (axis == Axis::Horizontal) != (x.abs() > y.abs())))
        {
            return Response::default();
        }
        // a cancellation ends this widget's sequence, so it must not take the next one
        if event.phase != Phase::Cancelled {
            cx.capture_scroll();
        }
        *active = event.continuous && matches!(event.phase, Phase::Started | Phase::Changed);
        Response {
            active: *active,
            activated: *active && !held,
            deactivated: held && !*active,
            released: held && event.phase == Phase::Ended,
            delta: event.delta,
            continuous: event.continuous,
        }
    }
}
