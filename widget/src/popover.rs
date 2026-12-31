use blit::{Context, Id, Scalar, Sides, Ui, input::Input};

use crate::{
    interact,
    layout::absolute::{self, Anchor, Sizing},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Close {
    #[default]
    Click,
    Exit,
    Manual,
}

blit::builder! {
    pub struct Popover<'a, T: Scalar> {
        new(open: &'a mut bool, anchor: Id),
        parent: Id = Id::ROOT,
        target_anchor: Anchor = Anchor::BottomLeft,
        child_anchor: Anchor = Anchor::TopLeft,
        x: T = T::ZERO,
        y: T = T::ZERO,
        #[into]
        width: Sizing<T> = Sizing::fit(),
        #[into]
        height: Sizing<T> = Sizing::fit(),
        flip: bool = true,
        clamp: bool = true,
        close: Close = Close::Click,
    }
}

impl<T: Scalar> Popover<'_, T> {
    pub fn begin<'ui, C>(self, mut ui: Ui<'ui, C>) -> Option<Ui<'ui, C>>
    where
        C: Context<Scalar = T>,
    {
        if !*self.open {
            return None;
        }
        let scope = ui.scope();
        let content_id = ui.resolve(scope, CONTENT);
        // content is a hit target so nothing behind it takes its input
        let content_hovered = ui.node(content_id).interact(interact::hover());
        let dismissed = match self.close {
            Close::Click => {
                let backdrop_id = ui.resolve(scope, BACKDROP);
                ui.node(backdrop_id).interact(interact::press()).activated
            }
            Close::Exit => {
                matches!(ui.input(), Input::MouseMove { .. } | Input::MouseLeave)
                    && !content_hovered
                    && !ui
                        .mouse_position()
                        .zip(ui.node(self.anchor).area())
                        .is_some_and(|(pos, area)| area.contains(pos))
            }
            Close::Manual => false,
        };
        if dismissed {
            *self.open = false;
            return None;
        }
        let place = absolute::place()
            .target_anchor(self.target_anchor)
            .child_anchor(self.child_anchor)
            .x(self.x)
            .y(self.y)
            .width(self.width)
            .height(self.height)
            .flip(self.flip)
            .clamp(self.clamp);
        let mut root = ui.layout(());
        if self.close == Close::Click {
            root.child()
                .key(scope, BACKDROP)
                .place(
                    self.parent,
                    absolute::place().width(Sizing::full()).height(Sizing::full()),
                )
                .parent(self.parent)
                .z_index(1)
                .insert(());
        }
        let mut node = root
            .into_child()
            .key(scope, CONTENT)
            .place(self.anchor, place)
            .layout(());
        node.parent(self.parent).z_index(1);
        if self.close == Close::Exit {
            // bridge the offset gap between anchor and content so moving across it stays hovered
            let hit = if self.flip {
                let horizontal = self.x.max(-self.x);
                let vertical = self.y.max(-self.y);
                Sides::new()
                    .top(vertical)
                    .right(horizontal)
                    .bottom(vertical)
                    .left(horizontal)
            } else {
                Sides::new()
                    .top(self.y.max(T::ZERO))
                    .right((-self.x).max(T::ZERO))
                    .bottom((-self.y).max(T::ZERO))
                    .left(self.x.max(T::ZERO))
            };
            node.hit(hit);
        }
        Some(node.into_child().ui())
    }
}

const BACKDROP: u8 = 0;
const CONTENT: u8 = 1;
