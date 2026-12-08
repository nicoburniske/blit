use blit::{Content, Paint, Ui};

blit::builder! {
    /// blurs previously painted content behind the drawing area
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct BackdropBlur {
        new(radius: f32),
    }
}

impl<C> Content<C> for BackdropBlur
where
    C: Paint<Self, Scalar = f32>,
{
    fn insert(self, ui: &mut Ui<'_, C>) {
        ui.paint(move |cx, area| cx.context_mut().paint(area, &self));
    }
}
