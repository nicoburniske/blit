use core::time::Duration;

use blit::{CaptureCx, ContactId, ContactSource, Context, InteractCx, Phase, builder, input::MouseButton};

builder! {
    /// captures one contact after it stays over the widget for `duration` seconds
    #[derive(Clone, Copy, Debug)]
    pub struct Interact {
        new(),
        duration: f32 = 0.5,
        /// accepts only touch contacts
        touch_only: bool = false,
    }
}

/// the response of [`Interact`]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Response {
    pub active: bool,
    pub activated: bool,
    pub deactivated: bool,
    pub released: bool,
    /// the contact for the active or released long press
    pub contact: Option<ContactId>,
}

impl<C: Context> blit::Interact<C> for Interact {
    type State = (Option<ContactId>, bool);
    type Response = Response;

    fn capture(&self, (pending, active): &mut Self::State, cx: &mut CaptureCx<'_, C::Scalar>) {
        if *active || cx.contacts().any(|contact| contact.owned) {
            return;
        }
        let Ok(duration) = Duration::try_from_secs_f32(self.duration.max(0.0)) else {
            return;
        };
        let candidate = cx.contacts().find(|contact| {
            let matches = contact.phase == Phase::Started
                || (*pending == Some(contact.id) && !matches!(contact.phase, Phase::Ended | Phase::Cancelled));
            let source = match contact.source {
                ContactSource::Touch(_) => true,
                ContactSource::Mouse(MouseButton::Primary) => !self.touch_only,
                ContactSource::Mouse(_) => false,
            };
            matches && contact.over && source
        });
        *pending = candidate.map(|contact| contact.id);
        let Some(contact) = candidate else {
            return;
        };
        let deadline = contact.started.saturating_add(duration);
        if cx.time() >= deadline {
            cx.capture(contact.id);
            *pending = None;
        } else {
            cx.wake_at(deadline);
        }
    }

    fn update(&self, (pending, active): &mut Self::State, cx: &mut InteractCx<'_, C::Scalar>) -> Response {
        let was_active = *active;
        let Some(contact) = cx.contacts().find(|contact| contact.owned) else {
            *active = false;
            return Response {
                deactivated: was_active,
                ..Response::default()
            };
        };
        *pending = None;
        *active = !matches!(contact.phase, Phase::Ended | Phase::Cancelled);
        let released = contact.phase == Phase::Ended;
        Response {
            active: *active,
            activated: !was_active,
            deactivated: !*active,
            released,
            contact: (*active || released).then_some(contact.id),
        }
    }
}
