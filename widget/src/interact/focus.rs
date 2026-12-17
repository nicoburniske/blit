use blit::{ContactSource, Context, InteractCx, Phase, input::MouseButton};

/// takes focus when pressed or tapped, returning whether this widget is focused
#[derive(Clone, Copy, Debug)]
pub struct Interact;

impl<C: Context> blit::Interact<C> for Interact {
    type State = ();
    type Response = bool;

    fn update(&self, _: &mut (), cx: &mut InteractCx<'_, C::Scalar>) -> bool {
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
