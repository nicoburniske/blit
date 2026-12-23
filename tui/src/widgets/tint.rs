use blit::{Content, Ui};

use crate::TuiContext;

blit::builder! {
    /// tints previously painted cells without replacing their text
    ///
    /// opacity ranges from zero to 255. Kitty images are unaffected.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Tint {
        new(color: [u8; 3], opacity: u8),
    }
}

impl<C> Content<C> for Tint
where
    C: blit::Context<Scalar = i32, Platform = TuiContext>,
{
    fn insert(self, ui: &mut Ui<'_, C>) {
        ui.paint(move |cx, area| {
            cx.context_mut()
                .platform_mut()
                .renderer
                .cells(area)
                .tint(self.color, self.opacity);
        });
    }
}
