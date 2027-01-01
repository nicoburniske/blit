use std::time::Duration;

use blit::{
    Axis, Constraints, Id, Point, Rect, Size, Tree, Ui,
    input::{
        Input, Modifiers, MouseButton, ScrollPhase,
        TouchPhase::{Down, Move, Up},
    },
};
use blit_widget::{
    Popover, Scroll, interact,
    layout::{absolute, flex},
    popover, scroll,
};

use super::{new_tree, pointer, step};

#[test]
fn popover_blocks_background_scroll() {
    let mut tree = new_tree();
    let mut open = true;
    let mut next = |input| {
        step(&mut tree, Duration::ZERO, input, |mut ui| {
            let background = ui.interact(interact::scroll()).delta;
            let mut content = Point::ZERO;
            let mut root = ui.layout(flex::column());
            let anchor = {
                let mut trigger = root.child().ui();
                let id = trigger.id();
                trigger.insert(());
                id
            };
            if let Some(mut ui) = Popover::new(&mut open, anchor).begin(root.child().ui()) {
                ui.constrain(Constraints::tight(Size::uniform(100.0)));
                content = ui.interact(interact::scroll().axis(Axis::Horizontal)).delta;
            }
            (background, content)
        })
    };
    next(Input::None);
    for (position, delta) in [
        (Point::new(150.0, 150.0), Point::new(0.0, 5.0)),
        (Point::new(20.0, 20.0), Point::new(0.0, 5.0)),
        (Point::new(20.0, 20.0), Point::new(5.0, 0.0)),
    ] {
        let (background, content) = next(Input::Scroll {
            position,
            delta,
            continuous: false,
            phase: ScrollPhase::Moved,
            modifiers: Modifiers::NONE,
        });
        assert_eq!(background, Point::ZERO);
        assert_eq!(content, Point::new(delta.x, 0.0));
    }
}

#[test]
fn popover_allows_child_touch_scroll() {
    let mut tree = new_tree();
    let mut open = true;
    let mut state = scroll::State::new();
    // whether the widget the popover was built in is pressed, and the child's offset
    let mut next = |input| {
        let behind = step(&mut tree, Duration::ZERO, input, |mut ui| {
            let behind = ui.interact(interact::press()).active;
            let mut root = ui.layout(flex::column());
            let anchor = {
                let mut trigger = root.child().ui();
                let id = trigger.id();
                trigger.insert(());
                id
            };
            if let Some(mut ui) = Popover::new(&mut open, anchor).begin(root.child().ui()) {
                ui.constrain(Constraints::tight(Size::new(100.0, 100.0)));
                Scroll::new(&mut state)
                    .begin(ui)
                    .content()
                    .constrain(Constraints::tight(Size::new(100.0, 400.0)))
                    .insert(());
            }
            behind
        });
        (behind, state.offset)
    };
    next(Input::None);
    // the press never reaches the widget the popover was built in
    assert!(!next(pointer(Some(1), Down, 50.0, 80.0)).0);
    assert!(!next(pointer(Some(1), Move, 50.0, 20.0)).0);
    let (behind, panned) = next(pointer(Some(1), Up, 50.0, 20.0));
    assert!(!behind && panned > 0.0);
    // a trackpad sequence that starts without movement still scrolls the child
    let wheel = |phase, y| Input::Scroll {
        position: Point::new(50.0, 50.0),
        delta: Point::new(0.0, y),
        continuous: true,
        phase,
        modifiers: Modifiers::NONE,
    };
    next(wheel(ScrollPhase::Started, 0.0));
    assert_ne!(next(wheel(ScrollPhase::Moved, 5.0)).1, panned);
    assert!(open);
}

#[test]
fn coasting_scroll_leaves_popover_presses() {
    let mut tree = new_tree();
    let mut open = true;
    let mut state = scroll::State::new();
    let mut time = Duration::ZERO;
    // whether the popover was clicked, the scroll it was built in is moving, and the popover area
    let mut frame = |input| {
        time += Duration::from_millis(16);
        let mut clicked = false;
        let mut target = Id::ROOT;
        step(&mut tree, time, input, |ui| {
            let anchor = ui.id();
            let mut content = Scroll::new(&mut state).begin(ui).content();
            content.constrain(Constraints::tight(Size::new(200.0, 2000.0)));
            let mut ui = Popover::new(&mut open, anchor)
                .close(popover::Close::Manual)
                .begin(content.layout(()).into_child().ui())
                .unwrap();
            ui.constrain(Constraints::tight(Size::uniform(50.0))).insert(());
            clicked |= ui.interact(interact::press()).clicked;
            target = ui.id();
        });
        (clicked, state.is_moving(), tree.area(target).unwrap())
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

// returns (trigger_id, content_id)
fn render(
    ui: Ui<'_, ()>,
    open: &mut bool,
    open_on_hover: bool,
    configure: impl FnOnce(Popover<'_, f32>) -> Popover<'_, f32>,
    content_size: Option<Size<f32>>,
) -> (Id, Option<Id>) {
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
    let content_id = popover.begin(root.child().ui()).map(|mut ui| {
        if let Some(size) = content_size {
            ui.constrain(Constraints::tight(size));
        }
        ui.insert(());
        ui.id()
    });
    (trigger_id, content_id)
}

#[test]
fn popover_uses_root_constraints_and_close_behavior() {
    let mut tree = Tree::new(Size::uniform(10.0));
    let mut open = false;

    step(&mut tree, Duration::ZERO, Input::None, |ui| {
        render(ui, &mut open, false, |p| p, Some(Size::new(4.0, 3.0)));
    });
    for (input, expected) in [
        (
            Input::MouseMove {
                position: Point::new(1.0, 0.5),
                modifiers: Modifiers::NONE,
            },
            true,
        ),
        (
            Input::MouseMove {
                position: Point::new(1.0, 1.5),
                modifiers: Modifiers::NONE,
            },
            true,
        ),
        (
            Input::MouseMove {
                position: Point::new(9.0, 9.0),
                modifiers: Modifiers::NONE,
            },
            false,
        ),
    ] {
        step(&mut tree, Duration::ZERO, input, |ui| {
            render(
                ui,
                &mut open,
                true,
                |p| p.y(1.0).close(popover::Close::Exit),
                Some(Size::new(4.0, 3.0)),
            );
        });
        assert_eq!(open, expected);
    }

    let mut expected = [true, true, false].into_iter();
    let mut content_area = None;
    for input in [
        Input::MouseDown {
            position: Point::new(1.0, 0.5),
            button: MouseButton::Primary,
            modifiers: Modifiers::NONE,
        },
        Input::MouseUp {
            position: Point::new(1.0, 0.5),
            button: MouseButton::Primary,
            modifiers: Modifiers::NONE,
            leave: false,
        },
        Input::MouseDown {
            position: Point::new(9.0, 9.0),
            button: MouseButton::Primary,
            modifiers: Modifiers::NONE,
        },
    ] {
        let released = matches!(input, Input::MouseUp { .. });
        let (trigger_id, content_id) = step(&mut tree, Duration::ZERO, input, |ui| {
            let ids = render(
                ui,
                &mut open,
                false,
                |p| {
                    p.width(absolute::Sizing::Target(2.5))
                        .height(absolute::Sizing::Target(4.0))
                },
                None,
            );
            assert_eq!(open, expected.next().unwrap());
            ids
        });
        if released {
            content_area = content_id.and_then(|id| tree.area(id));
            assert_eq!(tree.area(trigger_id), Some(Rect::new(0.0, 0.0, 2.0, 1.0)));
        }
    }
    assert_eq!(content_area, Some(Rect::new(0.0, 1.0, 5.0, 4.0)));
}
