use blit::{Container, Id, InteractCx, Scalar, Scope, Sides, Ui, input::Input};

use crate::{
    Context, interact,
    layout::{
        Align, absolute,
        absolute::{Anchor, Sizing},
        flex,
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PopoverClose {
    #[default]
    Click,
    Exit,
    Manual,
}

blit::builder! {
    pub struct Popover<'a, T: Scalar> {
        new(open: &'a mut bool),
        parent: Id = Id::ROOT,
        target_anchor: Anchor = Anchor::BottomLeft,
        child_anchor: Anchor = Anchor::TopLeft,
        x: T = T::ZERO,
        y: T = T::ZERO,
        #[into]
        width: Sizing<T> = Sizing::fit(),
        #[into]
        height: Sizing<T> = Sizing::fit(),
        #[into]
        hit: Sides<T> = Sides::all(T::ZERO),
        flip: bool = true,
        clamp: bool = true,
        open_on_hover: bool = false,
        close: PopoverClose = PopoverClose::Click,
    }
}

impl<T: Scalar> Popover<'_, T> {
    pub fn begin<'a, C>(self, mut ui: Ui<'a, C>) -> PopoverParts<'a, C>
    where
        C: Context<Scalar = T>,
    {
        let open = self.open;
        let scope = ui.scope();
        let trigger_id = ui.resolve(scope, TRIGGER);
        let content_id = ui.resolve(scope, CONTENT);
        let (press, trigger_area) = {
            let mut part = ui.node(trigger_id);
            (part.interact(interact::press()), part.area())
        };
        if self.open_on_hover && press.hovered {
            *open = true;
        } else if !self.open_on_hover && press.activated {
            *open = !*open;
        }
        // requested while closed too so the opening frame knows where the trigger is
        let areas = [trigger_area, ui.node(content_id).area()];
        if *open {
            let backdrop_id = ui.resolve(scope, BACKDROP);
            let backdrop = {
                let mut part = ui.node(backdrop_id);
                let backdrop = part.interact(interact::press());
                part.interact(BlockInput);
                backdrop
            };
            let content_hovered = ui.node(content_id).interact(BlockInput);
            let pointer_inside = content_hovered
                || ui
                    .mouse_position()
                    .is_some_and(|position| areas.into_iter().flatten().any(|area| area.contains(position)));
            if match (self.close, ui.input()) {
                (PopoverClose::Click, _) => backdrop.activated,
                (PopoverClose::Exit, Input::MouseMove { .. } | Input::MouseLeave) => !pointer_inside,
                _ => false,
            } {
                *open = false;
            }
        }
        let open = *open;
        let mut root = ui.layout(flex::column().align(Align::Start));
        if open && self.close != PopoverClose::Manual {
            root.child()
                .key(scope, BACKDROP)
                .place(
                    self.parent,
                    absolute::place().width(Sizing::full()).height(Sizing::full()),
                )
                .parent(self.parent)
                .z_index(1);
        }
        PopoverParts {
            root,
            scope,
            trigger_id,
            open,
            press,
            parent: self.parent,
            trigger_hit: self.hit,
            content_hit: if self.flip {
                let horizontal = self.x.max(T::ZERO - self.x);
                let vertical = self.y.max(T::ZERO - self.y);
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
            },
            place: absolute::place()
                .target_anchor(self.target_anchor)
                .child_anchor(self.child_anchor)
                .x(self.x)
                .y(self.y)
                .width(self.width)
                .height(self.height)
                .flip(self.flip)
                .clamp(self.clamp),
        }
    }
}

#[must_use]
pub struct PopoverTrigger<'a, C: Context> {
    pub ui: Ui<'a, C>,
    pub open: bool,
    pub press: interact::press::Response,
}

#[must_use]
pub struct PopoverParts<'ui, C: Context> {
    root: Container<'ui, C, flex::Layout<C::Scalar>>,
    scope: Scope,
    trigger_id: Id,
    open: bool,
    press: interact::press::Response,
    parent: Id,
    trigger_hit: Sides<C::Scalar>,
    content_hit: Sides<C::Scalar>,
    place: absolute::Place<C::Scalar>,
}

impl<'ui, C: Context> PopoverParts<'ui, C> {
    pub fn trigger(&mut self) -> PopoverTrigger<'_, C> {
        let mut node = self.root.child().key(self.scope, TRIGGER).layout(());
        node.hit(self.trigger_hit);
        PopoverTrigger {
            ui: node.into_child().ui(),
            open: self.open,
            press: self.press,
        }
    }

    pub fn content(self) -> Option<Ui<'ui, C>> {
        if !self.open {
            return None;
        }
        // stacks above the backdrop as its later sibling
        let mut node = self
            .root
            .into_child()
            .key(self.scope, CONTENT)
            .place(self.trigger_id, self.place)
            .layout(());
        node.parent(self.parent).z_index(1).hit(self.content_hit);
        Some(node.into_child().ui())
    }
}

const BACKDROP: u8 = 0;
const TRIGGER: u8 = 1;
const CONTENT: u8 = 2;

#[derive(Clone, Copy)]
struct BlockInput;

impl<C: Context> blit::Interact<C> for BlockInput {
    type State = ();
    type Response = bool;

    fn update(&self, _: &mut (), cx: &mut InteractCx<'_, C::Scalar>) -> bool {
        for mut contact in cx.contacts() {
            contact.capture();
        }
        cx.capture_scroll();
        cx.hovered()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use blit::{
        Axis, Constraints, FrameInfo, Point as InputPoint, Rect, Size, Tree,
        input::{Modifiers, MouseButton, ScrollPhase},
    };

    use super::*;
    use crate::{
        interact,
        test::{TestContext, step},
    };

    #[test]
    fn popover_blocks_background_scroll() {
        let mut tree = Tree::default();
        let mut open = true;
        let mut next = |input| {
            step(&mut tree, input, |mut ui: Ui<'_, TestContext>| {
                let background = ui.interact(interact::scroll()).delta;
                let mut content = InputPoint::ZERO;
                let mut popover = Popover::new(&mut open).width(100.0).height(100.0).begin(ui);
                let _ = popover.trigger();
                if let Some(mut ui) = popover.content() {
                    content = ui.interact(interact::scroll().axis(Axis::Horizontal)).delta;
                }
                (background, content)
            })
        };
        next(Input::None);
        for (position, delta) in [
            (InputPoint::new(150.0, 150.0), InputPoint::new(0.0, 5.0)),
            (InputPoint::new(20.0, 20.0), InputPoint::new(0.0, 5.0)),
            (InputPoint::new(20.0, 20.0), InputPoint::new(5.0, 0.0)),
        ] {
            let (background, content) = next(Input::Scroll {
                position,
                delta,
                continuous: false,
                phase: ScrollPhase::Moved,
                modifiers: Modifiers::NONE,
            });
            assert_eq!(background, InputPoint::ZERO);
            assert_eq!(content, InputPoint::new(delta.x, 0.0));
        }
    }

    // returns (trigger_id, content_id, popover_content_node)
    fn render(ui: Ui<'_, TestContext>, popover: Popover<'_, f32>) -> (Id, Option<Id>, Option<Id>) {
        let mut popover = popover.begin(ui);
        let trigger_id = {
            let mut trigger = popover.trigger();
            trigger.ui.constrain(Constraints::tight(Size::new(2.0, 1.0))).insert(());
            trigger.ui.id()
        };
        let (content_id, part) = if let Some(mut ui) = popover.content() {
            ui.constrain(Constraints::tight(Size::new(4.0, 3.0))).insert(());
            (Some(ui.id()), Some(ui.parent_id()))
        } else {
            (None, None)
        };
        (trigger_id, content_id, part)
    }

    #[test]
    fn popover_uses_root_constraints_and_close_behavior() {
        let mut tree = Tree::default();
        let mut context = TestContext;
        let info = FrameInfo::new(Size::uniform(10.0));
        let mut open = false;

        tree.build(
            &mut context,
            info,
            Duration::ZERO,
            Input::None,
            |ui: Ui<'_, TestContext>| render(ui, Popover::new(&mut open)),
        );
        tree.layout(&mut context);
        let mut expected = [true, true, false].into_iter();
        for input in [
            Input::MouseMove {
                position: InputPoint::new(1.0, 0.5),
                modifiers: Modifiers::NONE,
            },
            Input::MouseMove {
                position: InputPoint::new(1.0, 1.5),
                modifiers: Modifiers::NONE,
            },
            Input::MouseMove {
                position: InputPoint::new(9.0, 9.0),
                modifiers: Modifiers::NONE,
            },
        ] {
            tree.build(&mut context, info, Duration::ZERO, input, |ui: Ui<'_, TestContext>| {
                render(
                    ui,
                    Popover::new(&mut open)
                        .y(1.0)
                        .open_on_hover(true)
                        .close(PopoverClose::Exit),
                );
                assert_eq!(open, expected.next().unwrap());
            });
            tree.layout(&mut context);
        }

        let mut expected = [true, true, false].into_iter();
        let mut content_area = None;
        for input in [
            Input::MouseDown {
                position: InputPoint::new(1.0, 0.5),
                button: MouseButton::Primary,
                modifiers: Modifiers::NONE,
            },
            Input::MouseUp {
                position: InputPoint::new(1.0, 0.5),
                button: MouseButton::Primary,
                modifiers: Modifiers::NONE,
                leave: false,
            },
            Input::MouseDown {
                position: InputPoint::new(9.0, 9.0),
                button: MouseButton::Primary,
                modifiers: Modifiers::NONE,
            },
        ] {
            let released = matches!(input, Input::MouseUp { .. });
            let (trigger_id, content_id, part) =
                tree.build(&mut context, info, Duration::ZERO, input, |ui: Ui<'_, TestContext>| {
                    render(ui, Popover::new(&mut open).width(5.0).height(4.0))
                });
            assert_eq!(open, expected.next().unwrap());
            tree.layout(&mut context);
            if released {
                content_area = part.and_then(|id| tree.area(id));
                assert_eq!(
                    content_id.and_then(|id| tree.area(id)),
                    Some(Rect::new(0.0, 1.0, 4.0, 3.0))
                );
                assert_eq!(tree.area(trigger_id), Some(Rect::new(0.0, 0.0, 2.0, 1.0)));
            }
        }
        assert_eq!(content_area, Some(Rect::new(0.0, 1.0, 5.0, 4.0)));
    }
}
