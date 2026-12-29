use blit::{Axis, CaptureCx, ContactId, InteractCx, Point, Scalar, builder};

use super::{Trigger, drag};

builder! {
    /// drags a contact and tracks its velocity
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
    /// smoothed movement speed in units per second
    pub velocity: Point<f32>,
    /// the contact for the active or released fling
    pub contact: Option<ContactId>,
}

impl<T: Scalar> blit::Interact<T> for Interact {
    type State = (bool, u32, Point<f32>);
    type Response = Response<T>;

    fn capture(&self, (active, _, _): &mut Self::State, cx: &mut CaptureCx<'_, T>) {
        drag::Interact {
            axis: self.axis,
            trigger: self.trigger,
            on_press: self.on_press,
        }
        .capture(active, cx);
    }

    fn update(&self, (active, updated_ms, velocity): &mut Self::State, cx: &mut InteractCx<'_, T>) -> Self::Response {
        const STILL_MS: u32 = 80;
        const MIN_DT: f32 = 0.004;
        const SMOOTHING: f32 = 0.04;

        let drag = drag::Interact {
            axis: self.axis,
            trigger: self.trigger,
            on_press: self.on_press,
        }
        .update(active, cx);
        let now = cx.time().as_millis() as u32;
        if drag.activated {
            *updated_ms = cx
                .contacts()
                .find(|contact| contact.owned)
                .map_or(now, |contact| contact.started.as_millis() as u32);
        }
        if drag.active || drag.released {
            if now.wrapping_sub(*updated_ms) >= STILL_MS {
                *velocity = Point::ZERO;
                *updated_ms = now;
            }
            if drag.delta != Point::ZERO {
                let secs = now.wrapping_sub(*updated_ms) as f32 * 0.001;
                let denom = if *velocity == Point::ZERO && secs > 0.0 {
                    secs.max(MIN_DT)
                } else {
                    SMOOTHING + secs
                };
                *velocity = Point::new(
                    (SMOOTHING * velocity.x + drag.delta.x.to_f32()) / denom,
                    (SMOOTHING * velocity.y + drag.delta.y.to_f32()) / denom,
                );
                *updated_ms = now;
            }
        }
        let current = if drag.active || drag.released {
            *velocity
        } else {
            Point::ZERO
        };
        if !drag.active {
            *velocity = Point::ZERO;
        }
        Response {
            active: drag.active,
            activated: drag.activated,
            deactivated: drag.deactivated,
            released: drag.released,
            position: drag.position,
            delta: drag.delta,
            velocity: current,
            contact: drag.contact,
        }
    }
}
