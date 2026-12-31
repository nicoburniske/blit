use blit::{ContactSource, InteractCx, Phase, Scalar, input::MouseButton};

/// takes focus when pressed or tapped, returning whether this widget is focused
#[derive(Clone, Copy, Debug)]
pub struct Interact;

impl<T: Scalar> blit::Interact<T> for Interact {
    type State = ();
    type Response = bool;

    fn update(&self, _: &mut (), cx: &mut InteractCx<'_, T>) -> bool {
        if cx.contacts().any(|contact| match contact.source {
            ContactSource::Mouse(MouseButton::Primary) => contact.phase == Phase::Started,
            ContactSource::Touch(_) => contact.phase == Phase::Ended && contact.over,
            ContactSource::Mouse(_) => false,
        }) {
            cx.focus();
        }
        cx.focused()
    }
}
