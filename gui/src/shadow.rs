use core::hash::{Hash, Hasher};

use blit::{Content, LogicalPoint, LogicalRect, Paint, Ui};

use crate::{color::Color, style::BorderRadius};

blit::builder! {
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Shadow {
        new(color: Color),
        #[into]
        radius: BorderRadius = BorderRadius::new(),
        offset: LogicalPoint = LogicalPoint::new(0.0, 0.0),
        blur: f32 = 0.0,
        spread: f32 = 0.0,
        inset: bool = false,
    }
}

impl Shadow {
    pub fn bounds(self, area: LogicalRect) -> LogicalRect {
        if self.inset {
            return area;
        }
        let outset = self.spread + self.blur.max(0.0);
        LogicalRect {
            x: area.x + self.offset.x - outset,
            y: area.y + self.offset.y - outset,
            width: area.width + outset * 2.0,
            height: area.height + outset * 2.0,
        }
    }
}

impl<C> Content<C> for Shadow
where
    C: blit::Context<Scalar = f32>,
    C::Platform: Paint<Self, f32>,
{
    fn insert(self, ui: &mut Ui<'_, C>) {
        ui.paint(move |cx, area| cx.context_mut().platform_mut().paint(area, &self));
    }
}

impl Hash for Shadow {
    fn hash<H: Hasher>(&self, state: &mut H) {
        [
            self.radius.top_left,
            self.radius.top_right,
            self.radius.bottom_right,
            self.radius.bottom_left,
            self.offset.x,
            self.offset.y,
            self.blur,
            self.spread,
        ]
        .map(|value| if value == 0.0 { 0 } else { value.to_bits() })
        .hash(state);
        self.color.hash(state);
        self.inset.hash(state);
    }
}
