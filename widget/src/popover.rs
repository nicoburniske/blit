use blit::{Id, Scalar, Sides, Ui, input::Input};

use crate::{
    Context, interact,
    layout::absolute::{self, Anchor, Sizing},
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
        close: PopoverClose = PopoverClose::Click,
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
            PopoverClose::Click => {
                let backdrop_id = ui.resolve(scope, BACKDROP);
                ui.node(backdrop_id).interact(interact::press()).activated
            }
            PopoverClose::Exit => {
                matches!(ui.input(), Input::MouseMove { .. } | Input::MouseLeave)
                    && !content_hovered
                    && !ui
                        .mouse_position()
                        .zip(ui.node(self.anchor).area())
                        .is_some_and(|(pos, area)| area.contains(pos))
            }
            PopoverClose::Manual => false,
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
        if self.close == PopoverClose::Click {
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
        if self.close == PopoverClose::Exit {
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use blit::{
        Axis, Constraints, FrameInfo, Point as InputPoint, Rect, Size, Tree,
        input::{
            Modifiers, MouseButton, ScrollPhase,
            TouchPhase::{Down, Move, Up},
        },
    };

    use super::*;
    use crate::{
        interact,
        layout::flex,
        scroll::{Scroll, ScrollState},
        test::{TestContext, pointer, step},
    };

    #[test]
    fn popover_blocks_background_scroll() {
        let mut tree = Tree::default();
        let mut open = true;
        let mut next = |input| {
            step(&mut tree, input, |mut ui: Ui<'_, TestContext>| {
                let background = ui.interact(interact::scroll()).delta;
                let mut content = InputPoint::ZERO;
                let mut root = ui.layout(flex::column());
                let anchor = {
                    let mut trigger = root.child().ui();
                    let id = trigger.id();
                    trigger.insert(());
                    id
                };
                if let Some(mut ui) = Popover::new(&mut open, anchor)
                    .width(100.0)
                    .height(100.0)
                    .begin(root.child().ui())
                {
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

    #[test]
    fn popover_allows_child_touch_scroll() {
        let mut tree = Tree::default();
        let mut open = true;
        let mut scroll = ScrollState::new();
        // whether the widget the popover was built in is pressed, and the child's offset
        let mut next = |input| {
            let behind = step(&mut tree, input, |mut ui: Ui<'_, TestContext>| {
                let behind = ui.interact(interact::press()).active;
                let mut root = ui.layout(flex::column());
                let anchor = {
                    let mut trigger = root.child().ui();
                    let id = trigger.id();
                    trigger.insert(());
                    id
                };
                if let Some(mut ui) = Popover::new(&mut open, anchor)
                    .width(100.0)
                    .height(100.0)
                    .begin(root.child().ui())
                {
                    ui.constrain(Constraints::tight(Size::new(100.0, 100.0)));
                    Scroll::new(&mut scroll)
                        .begin(ui)
                        .content()
                        .constrain(Constraints::tight(Size::new(100.0, 400.0)))
                        .insert(());
                }
                behind
            });
            (behind, scroll.offset)
        };
        next(Input::None);
        // the press never reaches the widget the popover was built in
        assert!(!next(pointer(Some(1), Down, 50.0, 80.0)).0);
        assert!(!next(pointer(Some(1), Move, 50.0, 20.0)).0);
        let (behind, panned) = next(pointer(Some(1), Up, 50.0, 20.0));
        assert!(!behind && panned > 0.0);
        // a trackpad sequence that starts without movement still scrolls the child
        let scroll = |phase, y| Input::Scroll {
            position: InputPoint::new(50.0, 50.0),
            delta: InputPoint::new(0.0, y),
            continuous: true,
            phase,
            modifiers: Modifiers::NONE,
        };
        next(scroll(ScrollPhase::Started, 0.0));
        assert_ne!(next(scroll(ScrollPhase::Moved, 5.0)).1, panned);
        assert!(open);
    }

    #[test]
    fn coasting_scroll_leaves_popover_presses() {
        let mut tree = Tree::<TestContext>::default();
        let mut open = true;
        let mut scroll = ScrollState::new();
        let mut time = Duration::ZERO;
        // whether the popover was clicked, the scroll it was built in is moving, and the popover area
        let mut frame = |input| {
            time += Duration::from_millis(16);
            let (clicked, popover) = tree.build(
                &mut TestContext,
                FrameInfo::new(Size::uniform(200.0)),
                time,
                input,
                |ui: Ui<'_, TestContext>| {
                    let anchor = ui.id();
                    let mut content = Scroll::new(&mut scroll).begin(ui).content();
                    content.constrain(Constraints::tight(Size::new(200.0, 2000.0)));
                    let mut ui = Popover::new(&mut open, anchor)
                        .width(50.0)
                        .height(50.0)
                        .close(PopoverClose::Manual)
                        .begin(content.layout(()).into_child().ui())
                        .unwrap();
                    ui.constrain(Constraints::tight(Size::uniform(50.0))).insert(());
                    (ui.interact(interact::press()).clicked, ui.id())
                },
            );
            tree.layout(&mut TestContext);
            (clicked, scroll.is_moving(), tree.area(popover).unwrap())
        };
        frame(Input::None);
        let (_, _, area) = frame(Input::None);
        let (x, y) = (area.x + 25.0, area.y + 25.0);
        // fling the scroll beside the popover
        let beside = if x < 100.0 { 180.0 } else { 20.0 };
        frame(pointer(Some(1), Down, beside, 150.0));
        frame(pointer(Some(1), Move, beside, 50.0));
        frame(pointer(Some(1), Up, beside, 50.0));
        assert!(frame(Input::None).1);
        // a tap on the popover clicks it and leaves the scroll coasting
        assert!(frame(pointer(Some(2), Down, x, y)).1);
        assert!(frame(pointer(Some(2), Up, x, y)).0);
    }

    // returns (trigger_id, content_id, popover_content_node)
    fn render(
        ui: Ui<'_, TestContext>,
        open: &mut bool,
        open_on_hover: bool,
        configure: impl FnOnce(Popover<'_, f32>) -> Popover<'_, f32>,
    ) -> (Id, Option<Id>, Option<Id>) {
        let mut root = ui.layout(flex::column());
        let trigger_id = {
            let mut trigger = root.child().ui();
            let trigger_id = trigger.id();
            let press = trigger.interact(interact::press());
            if open_on_hover && press.hovered {
                *open = true;
            } else if !open_on_hover && press.activated {
                *open = !*open;
            }
            trigger.constrain(Constraints::tight(Size::new(2.0, 1.0))).insert(());
            trigger_id
        };
        let popover = configure(Popover::new(open, trigger_id));
        let (content_id, part) = if let Some(mut ui) = popover.begin(root.child().ui()) {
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
            |ui: Ui<'_, TestContext>| render(ui, &mut open, false, |p| p),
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
                render(ui, &mut open, true, |p| p.y(1.0).close(PopoverClose::Exit));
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
                    render(ui, &mut open, false, |p| p.width(5.0).height(4.0))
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
