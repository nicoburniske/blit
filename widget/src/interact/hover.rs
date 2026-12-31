use blit::{InteractCx, Scalar};

/// whether the pointer is over this widget or anything built inside it
#[derive(Clone, Copy, Debug)]
pub struct Interact;

impl<T: Scalar> blit::Interact<T> for Interact {
    type Response = bool;
    type State = ();

    fn update(&self, _: &mut (), cx: &mut InteractCx<'_, T>) -> bool {
        cx.hovered()
    }
}
