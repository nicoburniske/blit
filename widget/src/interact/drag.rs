use blit::{Axis, CaptureCx, ContactId, ContactSource, Context, InteractCx, Phase, Point, Scalar, builder};

use super::Trigger;

builder! {
    /// follows one contact once it moves past its slop
    ///
    /// with an `axis`, starts only when movement is mostly along it
    #[derive(Clone, Copy, Debug)]
    pub struct Interact {
        new(),
        #[into]
        axis: Option<Axis> = None,
        trigger: Trigger = Trigger::PRIMARY,
        /// starts the drag as the press lands, without waiting for movement or letting the widgets inside see it
        on_press: bool = false,
    }
}

/// the response of [`Interact`]
///
/// `activated` implies `active` unless `deactivated`, and `released` implies `deactivated`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Response<T> {
    /// a contact is being dragged
    pub active: bool,
    pub activated: bool,
    pub deactivated: bool,
    /// the drag ended by letting go rather than by cancellation or its widget disappearing
    pub released: bool,
    pub position: Point<T>,
    /// movement since the previous update, or since the press when activated
    pub delta: Point<T>,
    /// the contact for the active or released drag
    pub contact: Option<ContactId>,
}

impl<C: Context> blit::Interact<C> for Interact {
    /// whether a drag was active on the previous update
    type State = bool;
    type Response = Response<C::Scalar>;

    fn capture(&self, active: &mut bool, cx: &mut CaptureCx<'_, C::Scalar>) {
        if *active || cx.contacts().any(|contact| contact.owned) {
            return;
        }
        let slop = cx.slop();
        for contact in cx.contacts() {
            if !self.trigger.matches(contact.source) {
                continue;
            }
            let slop = match contact.source {
                ContactSource::Touch(_) => slop.touch,
                ContactSource::Mouse(_) => slop.mouse,
            }
            .to_f32();
            let x = (contact.position.x - contact.origin.x).to_f32();
            let y = (contact.position.y - contact.origin.y).to_f32();
            let distance = x * x + y * y;
            let moved = if x.abs() > y.abs() {
                Axis::Horizontal
            } else {
                Axis::Vertical
            };
            // capture the first contact as it lands or past its slop along the axis if there is one
            let starts = match contact.phase {
                Phase::Started => self.on_press,
                Phase::Changed | Phase::Ended => {
                    distance != 0.0 && distance >= slop * slop && self.axis.is_none_or(|axis| axis == moved)
                }
                Phase::Held | Phase::Cancelled => false,
            };
            if starts {
                cx.capture(contact.id);
                break;
            }
        }
    }

    fn update(&self, active: &mut bool, cx: &mut InteractCx<'_, C::Scalar>) -> Self::Response {
        let was_active = *active;
        let Some(contact) = cx.contacts().find(|contact| contact.owned) else {
            *active = false;
            // a contact this widget lost ends the drag without a release
            return Response {
                deactivated: was_active,
                ..Response::default()
            };
        };
        // a release past the threshold starts and ends in one update
        *active = !matches!(contact.phase, Phase::Ended | Phase::Cancelled);
        let released = contact.phase == Phase::Ended;
        Response {
            active: *active,
            activated: !was_active,
            deactivated: !*active,
            released,
            position: contact.position,
            delta: if was_active {
                contact.delta
            } else {
                Point::new(
                    contact.position.x - contact.origin.x,
                    contact.position.y - contact.origin.y,
                )
            },
            contact: (*active || released).then_some(contact.id),
        }
    }
}
