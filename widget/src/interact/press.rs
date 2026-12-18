use blit::{ContactId, ContactSource, Context, InteractCx, Phase, input::MouseButton};

/// clicks and press feedback
#[derive(Clone, Copy, Debug)]
pub struct Interact;

/// the response of [`Interact`]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Response {
    pub active: bool,
    pub activated: bool,
    pub deactivated: bool,
    pub hovered: bool,
    pub clicked: bool,
    /// the contact for the active press or completed click
    pub contact: Option<ContactId>,
}

impl<C: Context> blit::Interact<C> for Interact {
    /// the press in progress
    type State = Option<ContactId>;
    type Response = Response;

    fn update(&self, press: &mut Option<ContactId>, cx: &mut InteractCx<'_, C::Scalar>) -> Self::Response {
        let was_active = press.is_some();
        let mut active = false;
        let mut clicked = false;
        let mut contact_id = None;
        // claims last one update, so keep claiming while no capture takes it
        if let Some(id) = *press
            && let Some(contact) = cx.contacts().find(|contact| contact.id == id)
            && cx.claim(contact.id)
        {
            active = !matches!(contact.phase, Phase::Ended | Phase::Cancelled);
            clicked = contact.phase == Phase::Ended && contact.over;
            if active || clicked {
                contact_id = Some(contact.id);
            }
        }
        // one press at a time, deeper widgets claimed theirs first
        if !active {
            *press = None;
            if let Some(contact) = cx.contacts().find(|contact| {
                contact.phase == Phase::Started
                    && matches!(
                        contact.source,
                        ContactSource::Touch(_) | ContactSource::Mouse(MouseButton::Primary)
                    )
            }) && cx.claim(contact.id)
            {
                *press = Some(contact.id);
                active = true;
                contact_id = Some(contact.id);
            }
        }
        Response {
            active,
            activated: active && !was_active,
            deactivated: was_active && !active,
            hovered: cx.hovered(),
            clicked,
            contact: contact_id,
        }
    }
}
