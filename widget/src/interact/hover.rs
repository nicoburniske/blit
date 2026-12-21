use blit::{Context, InteractCx};

/// whether the pointer is over this widget or anything built inside it
#[derive(Clone, Copy, Debug)]
pub struct Interact;

impl<C: Context> blit::Interact<C> for Interact {
    type Response = bool;
    type State = ();

    fn update(&self, _: &mut (), cx: &mut InteractCx<'_, C::Scalar>) -> bool {
        cx.hovered()
    }
}
