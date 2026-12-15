use blit::{Content, Paint, Ui};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Clear;

impl<C: Paint<Clear, Scalar = f32>> Content<C> for Clear {
    fn insert(self, ui: &mut Ui<'_, C>) {
        ui.paint(move |cx, area| cx.context_mut().paint(area, &self));
    }
}
