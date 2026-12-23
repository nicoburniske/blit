use blit::{Content, Paint, Ui};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Clear;

impl<C> Content<C> for Clear
where
    C: blit::Context<Scalar = f32>,
    C::Platform: Paint<Clear, f32>,
{
    fn insert(self, ui: &mut Ui<'_, C>) {
        ui.paint(move |cx, area| cx.context_mut().platform_mut().paint(area, &self));
    }
}
