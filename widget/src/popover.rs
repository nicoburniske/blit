use blit::{Constraints, Context, Id, Scalar, Size, Ui, input::Input};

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
        width: Sizing = Sizing::Fit,
        height: Sizing = Sizing::Fit,
        flip: bool = true,
        clamp: bool = true,
        close: Close = Close::Click,
    }
}

impl<T: Scalar> Popover<'_, T> {
    pub fn begin<'ui, C>(self, ui: Ui<'ui, C>) -> Option<Ui<'ui, C>>
    where
        C: Context<Scalar = T>,
    {
        if !*self.open {
            return None;
        }
        let mut root = ui.layout(());
        let scope = root.scope();
        let content_id = root.resolve(scope, CONTENT);
        // content is a hit target so nothing behind it takes its input
        let content_hovered = root.node(content_id).interact(interact::hover());
        match self.close {
            Close::Click => {
                let backdrop = root.resolve(scope, BACKDROP);
                if root.node(backdrop).interact(interact::press()).activated {
                    *self.open = false;
                    return None;
                }
                root.child()
                    .key(scope, BACKDROP)
                    .place(
                        self.parent,
                        absolute::place().width(Sizing::Parent(1.0)).height(Sizing::Parent(1.0)),
                    )
                    .parent(self.parent)
                    .z_index(1)
                    .insert(());
            }
            Close::Exit => {
                let mut hovered = content_hovered | root.node(self.anchor).interact(interact::hover());
                for key in [BRIDGE_X, BRIDGE_Y] {
                    let id = root.resolve(scope, key);
                    hovered |= root.node(id).interact(interact::hover());
                }
                let content = root.node(content_id).area();
                if content.is_some() && !hovered && matches!(root.input(), Input::MouseMove { .. } | Input::MouseLeave)
                {
                    *self.open = false;
                    return None;
                }
                // gap strips between anchor and content so crossing an offset stays hovered
                //   [anchor] x
                //   yyyyyyyy x yyyyyyyyy
                //            x [content]
                match root.node(self.anchor).area().zip(content) {
                    Some((anchor, content)) => {
                        let bounds = anchor.union(content);
                        let gx0 = anchor.x.endpoint(anchor.width).min(content.x.endpoint(content.width));
                        let gx1 = anchor.x.max(content.x);
                        let gy0 = anchor.y.endpoint(anchor.height).min(content.y.endpoint(content.height));
                        let gy1 = anchor.y.max(content.y);
                        for (key, x, y, width, height) in [
                            (BRIDGE_X, gx0, bounds.y, gx1 - gx0, bounds.height),
                            (BRIDGE_Y, bounds.x, gy0, bounds.width, gy1 - gy0),
                        ] {
                            if width > T::ZERO && height > T::ZERO {
                                root.child()
                                    .key(scope, key)
                                    .place(Id::ROOT, absolute::place().x(x).y(y))
                                    .constrain(Constraints::tight(Size::new(width, height)))
                                    .parent(self.parent)
                                    .z_index(1)
                                    .insert(());
                            }
                        }
                    }
                    None => root.discard_frame(),
                }
            }
            Close::Manual => {}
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
        let mut node = root.into_child().key(scope, CONTENT).place(self.anchor, place);
        node.parent(self.parent).z_index(1);
        Some(node)
    }
}

const BACKDROP: u8 = 0;
const CONTENT: u8 = 1;
const BRIDGE_X: u8 = 2;
const BRIDGE_Y: u8 = 3;
