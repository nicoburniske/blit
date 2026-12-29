use std::{cell::Cell, time::Duration};

use blit::{
    Axis, CaptureCx, Fit, Interact, InteractCx, Phase, Point, Rect, Scope, Size, Slop, Tree, Ui,
    input::{
        Input, Modifiers, MouseButton, ScrollPhase,
        TouchPhase::{self, Cancel, Down, Move, Up},
    },
};
use blit_widget::{
    Scroll,
    interact::{self, drag},
    layout::rect,
    scroll,
};

fn new_tree() -> Tree<()> {
    let mut tree = Tree::new(Size::uniform(200.0));
    tree.set_slop(Slop::new().touch(6.0).mouse(2.0));
    tree
}

fn step<O>(tree: &mut Tree<()>, time: Duration, input: Input<f32>, mut build: impl FnMut(Ui<'_, ()>) -> O) -> O {
    let mut output = None;
    tree.build(&mut (), time, input, |ui| output = Some(build(ui)));
    tree.layout(&mut ());
    output.unwrap()
}

fn pointer(id: Option<u64>, phase: TouchPhase, x: f32, y: f32) -> Input<f32> {
    let position = Point::new(x, y);
    match (id, phase) {
        (Some(id), phase) => Input::Touch { id, position, phase },
        (None, Down) => Input::MouseDown {
            position,
            button: MouseButton::Primary,
            modifiers: Modifiers::NONE,
        },
        (None, Move) => Input::MouseMove {
            position,
            modifiers: Modifiers::NONE,
        },
        (None, Up) => Input::MouseUp {
            position,
            button: MouseButton::Primary,
            modifiers: Modifiers::NONE,
            leave: false,
        },
        (None, Cancel) => Input::Cancel,
    }
}

fn wheel(position: Point<f32>, delta: Point<f32>, continuous: bool, phase: ScrollPhase) -> Input<f32> {
    Input::Scroll {
        position,
        delta,
        modifiers: Modifiers::NONE,
        continuous,
        phase,
    }
}

#[derive(Clone, Copy)]
struct Pinch;

impl Interact<f32> for Pinch {
    type State = bool;
    type Response = Option<f32>;

    fn capture(&self, active: &mut bool, cx: &mut CaptureCx<'_, f32>) {
        if *active {
            return;
        }
        let mut contacts = cx
            .contacts()
            .filter(|contact| !matches!(contact.phase, Phase::Ended | Phase::Cancelled));
        let (Some(a), Some(b)) = (contacts.next(), contacts.next()) else {
            return;
        };
        cx.capture(a.id);
        cx.capture(b.id);
    }

    fn update(&self, active: &mut bool, cx: &mut InteractCx<'_, f32>) -> Option<f32> {
        let mut owned = cx.contacts().filter(|contact| contact.owned);
        let (Some(a), Some(b)) = (owned.next(), owned.next()) else {
            *active = false;
            return None;
        };
        if matches!(a.phase, Phase::Ended | Phase::Cancelled) || matches!(b.phase, Phase::Ended | Phase::Cancelled) {
            *active = false;
            return None;
        }
        *active = true;
        Some((b.position.x - a.position.x).hypot(b.position.y - a.position.y))
    }
}

#[test]
fn presses() {
    for id in [None, Some(1)] {
        let mut tree = new_tree();
        let mut last_contact = None;
        let mut press = |input| {
            step(&mut tree, Duration::ZERO, input, |mut ui| {
                let press = ui.interact(interact::press());
                last_contact = press.contact.or(last_contact);
                (
                    press,
                    last_contact
                        .and_then(|id| ui.contact(id))
                        .map(|contact| contact.position),
                    ui.mouse_position(),
                )
            })
        };
        assert_eq!(press(Input::None).0.contact, None);
        let (down, position, mouse) = press(pointer(id, Down, 10.0, 10.0));
        assert!(down.active && down.activated && !down.clicked);
        assert_eq!(position, Some(Point::new(10.0, 10.0)));
        assert_eq!(mouse, id.is_none().then_some(Point::new(10.0, 10.0)));
        let (held, _, _) = press(Input::None);
        assert!(held.active && !held.activated && held.contact == down.contact);
        let (moved, _, mouse) = press(pointer(id, Move, 11.0, 10.0));
        assert_eq!(moved.contact, down.contact);
        // a second contact does not disturb the held press
        for phase in [Down, Move, Up] {
            let (held, position, cursor) = press(pointer(Some(2), phase, 100.0, 100.0));
            assert!(held.active && !held.activated && !held.clicked);
            assert_eq!(held.contact, down.contact);
            assert_eq!(position, Some(Point::new(11.0, 10.0)));
            assert_eq!(cursor, mouse);
        }
        // moving past slop inside a standalone button, or out and back, still clicks
        assert!(press(pointer(id, Move, 300.0, 10.0)).0.active);
        assert!(press(pointer(id, Move, 50.0, 10.0)).0.active);
        let (up, position, _) = press(pointer(id, Up, 50.0, 10.0));
        assert!(up.clicked && up.deactivated && !up.active && up.contact == down.contact);
        assert_eq!(position, Some(Point::new(50.0, 10.0)));
        assert_eq!(press(Input::None).0.contact, None);

        // release outside bounds or cancel does not click
        for (phase, y) in [(Up, 300.0), (Cancel, 10.0)] {
            press(pointer(id, Down, 10.0, 10.0));
            let (ended, position, _) = press(pointer(id, phase, 10.0, y));
            assert!(ended.deactivated && !ended.active && !ended.clicked && ended.contact.is_none());
            assert_eq!(position, Some(Point::new(10.0, y)));
            assert_eq!(press(Input::None).1, None);
        }
    }
}

#[test]
fn button_inside_scroll_clicks_or_cancels_on_pan() {
    for ending in [Up, Cancel] {
        let mut tree = new_tree();
        let mut scroll_state = scroll::State::<f32>::new();
        let mut time = 0u64;
        let mut frame = |input| {
            time += 16;
            let press = step(&mut tree, Duration::from_millis(time), input, |ui| {
                let scroll = Scroll::new(&mut scroll_state).begin(ui);
                let mut content = scroll.content();
                content.fit(Fit::exact(Size::new(200.0, 1000.0)));
                let mut button = content.layout(()).into_child().ui();
                button.fit(Fit::exact(Size::new(200.0, 200.0)));
                button.interact(interact::press())
            });
            (press, scroll_state.offset)
        };
        frame(Input::None);
        frame(Input::None);

        // small jitter clicks
        let (press, offset) = frame(pointer(Some(1), Down, 50.0, 100.0));
        assert!(press.active && press.activated && offset == 0.0);
        assert!(frame(pointer(Some(1), Move, 50.0, 97.0)).0.active);
        let (press, offset) = frame(pointer(Some(1), Up, 50.0, 97.0));
        assert!(press.clicked && press.deactivated && offset == 0.0);

        // drag past slop cancels button in the same frame and scrolls
        assert!(frame(pointer(Some(2), Down, 50.0, 100.0)).0.active);
        let (press, offset) = frame(pointer(Some(2), Move, 50.0, 70.0));
        assert!(press.deactivated && !press.active && press.contact.is_none() && offset > 0.0);
        assert!(!frame(pointer(Some(2), ending, 50.0, 70.0)).0.clicked);
    }
}

#[test]
fn drags_pick_contacts_by_axis_and_cancel_on_unmount() {
    let idle = drag::Response::default();
    let dragging = |contact, x, y, dx, dy| drag::Response {
        active: true,
        position: Point::new(x, y),
        delta: Point::new(dx, dy),
        contact,
        ..idle
    };
    let let_go = |contact, x, y, dx, dy| drag::Response {
        active: false,
        deactivated: true,
        released: true,
        ..dragging(contact, x, y, dx, dy)
    };
    let mut tree = new_tree();
    let build = |mut ui: Ui<'_, ()>| {
        let pan = ui.interact(interact::drag().axis(Axis::Vertical));
        let slider = ui
            .layout(())
            .child()
            .ui()
            .interact(interact::drag().axis(Axis::Horizontal));
        (pan, slider)
    };
    let mut next = |input| step(&mut tree, Duration::ZERO, input, build);
    next(Input::None);
    next(pointer(Some(1), Down, 10.0, 10.0));
    assert_eq!(next(pointer(Some(1), Move, 12.0, 10.0)), (idle, idle));
    let first = next(pointer(Some(1), Move, 30.0, 10.0));
    let contact = first.1.contact;
    assert!(contact.is_some());
    let activated = drag::Response {
        activated: true,
        ..dragging(contact, 30.0, 10.0, 20.0, 0.0)
    };
    assert_eq!(first, (idle, activated));
    // a held drag ignores a second contact until the first ends
    let held = dragging(contact, 30.0, 10.0, 0.0, 0.0);
    assert_eq!(next(pointer(Some(2), Down, 50.0, 50.0)), (idle, held));
    assert_eq!(next(pointer(Some(2), Move, 80.0, 50.0)), (idle, held));
    assert_eq!(
        next(pointer(Some(1), Up, 35.0, 10.0)),
        (idle, let_go(contact, 35.0, 10.0, 5.0, 0.0))
    );
    let taken = next(pointer(Some(2), Move, 90.0, 50.0));
    assert!(taken.1.activated && taken.1.active && taken.1.delta == Point::new(40.0, 0.0));
    next(pointer(Some(2), Up, 90.0, 50.0));

    // vertical movement goes to the pan and stays there
    next(pointer(Some(3), Down, 10.0, 10.0));
    let panned = next(pointer(Some(3), Move, 10.0, 30.0));
    assert!(panned.0.activated && panned.0.contact.is_some() && panned.1 == idle);
    assert_eq!(
        next(pointer(Some(3), Move, 60.0, 30.0)),
        (dragging(panned.0.contact, 60.0, 30.0, 50.0, 0.0), idle)
    );
    let cancelled = drag::Response {
        released: false,
        ..let_go(None, 60.0, 30.0, 0.0, 0.0)
    };
    assert_eq!(next(Input::Cancel), (cancelled, idle));

    // removing the dragged widget cancels without release
    let mut tree = new_tree();
    let mounted = Cell::new(true);
    let build = |mut ui: Ui<'_, ()>| {
        let handle = ui.resolve(Scope::ROOT, 1000u32);
        let drag = ui.node(handle).interact(interact::drag());
        if mounted.get() {
            ui.layout(()).child().key(Scope::ROOT, 1000u32).insert(());
        }
        drag
    };
    let mut next = |input| step(&mut tree, Duration::ZERO, input, build);
    next(Input::None);
    next(pointer(Some(1), Down, 10.0, 10.0));
    assert!(next(pointer(Some(1), Move, 40.0, 10.0)).active);
    mounted.set(false);
    next(pointer(Some(1), Move, 50.0, 10.0));
    let removed = next(Input::None);
    assert!(removed.deactivated && !removed.released && !removed.active);
}

#[test]
fn nested_scroll_touch_and_wheel() {
    let mut tree = new_tree();
    let mut outer = scroll::State::<f32>::new();
    let mut inner = scroll::State::<f32>::new();
    let mut time = 0u64;
    let mut frame = |outer: &mut scroll::State<f32>, inner: &mut scroll::State<f32>, input| {
        time += 16;
        step(&mut tree, Duration::from_millis(time), input, |ui| {
            let outer_scroll = Scroll::new(outer).axis(Axis::Vertical).begin(ui);
            let mut content = outer_scroll.content();
            content.fit(Fit::exact(Size::new(200.0, 1000.0)));
            let inner_scroll = Scroll::new(inner)
                .axis(Axis::Horizontal)
                .begin(content.layout(()).into_child().ui());
            inner_scroll.content().fit(Fit::exact(Size::new(1000.0, 200.0)));
        });
        (outer.offset, inner.offset)
    };
    frame(&mut outer, &mut inner, Input::None);
    frame(&mut outer, &mut inner, Input::None);

    // horizontal touch pans inner only, vertical touch pans outer only
    frame(&mut outer, &mut inner, pointer(Some(1), Down, 100.0, 100.0));
    let (y, x) = frame(&mut outer, &mut inner, pointer(Some(1), Move, 60.0, 100.0));
    assert!(y == 0.0 && x > 0.0);
    frame(&mut outer, &mut inner, pointer(Some(1), Up, 60.0, 100.0));
    inner.stop();
    frame(&mut outer, &mut inner, Input::None);

    let prev_x = inner.offset;
    frame(&mut outer, &mut inner, pointer(Some(2), Down, 100.0, 100.0));
    let (y, x) = frame(&mut outer, &mut inner, pointer(Some(2), Move, 100.0, 60.0));
    assert!(y > 0.0 && x == prev_x);
    frame(&mut outer, &mut inner, pointer(Some(2), Up, 100.0, 60.0));

    // discrete wheel and continuous trackpad follow axis
    let pos = Point::new(100.0, 100.0);
    outer.jump_to(0.0);
    inner.jump_to(0.0);
    frame(&mut outer, &mut inner, Input::None);
    let (y, x) = frame(
        &mut outer,
        &mut inner,
        wheel(pos, Point::new(20.0, 2.0), false, ScrollPhase::Moved),
    );
    assert!(y == 0.0 && x > 0.0);
    let prev_x = x;
    let (y, x) = frame(
        &mut outer,
        &mut inner,
        wheel(pos, Point::new(2.0, 20.0), false, ScrollPhase::Moved),
    );
    assert!(y > 0.0 && x == prev_x);

    outer.jump_to(0.0);
    inner.jump_to(0.0);
    frame(&mut outer, &mut inner, Input::None);
    frame(
        &mut outer,
        &mut inner,
        wheel(pos, Point::ZERO, true, ScrollPhase::Started),
    );
    let (y, x) = frame(
        &mut outer,
        &mut inner,
        wheel(pos, Point::new(1.0, 15.0), true, ScrollPhase::Moved),
    );
    assert!(y > 0.0 && x == 0.0);
    let (y2, x2) = frame(
        &mut outer,
        &mut inner,
        wheel(pos, Point::new(30.0, 5.0), true, ScrollPhase::Moved),
    );
    assert!(y2 > y && x2 == 0.0);
    frame(
        &mut outer,
        &mut inner,
        wheel(pos, Point::ZERO, true, ScrollPhase::Ended),
    );
}

#[test]
fn nested_buttons_inside_vertical_scroll() {
    let mut tree = new_tree();
    let mut scroll_state = scroll::State::<f32>::new();
    let mut time = 0u64;
    let mut frame = |input| {
        time += 16;
        let (card, inner) = step(&mut tree, Duration::from_millis(time), input, |ui| {
            let scroll = Scroll::new(&mut scroll_state).begin(ui);
            let mut content = scroll.content();
            content.fit(Fit::exact(Size::new(200.0, 1000.0)));
            let mut card = content.layout(()).into_child().ui();
            card.fit(Fit::exact(Size::new(200.0, 200.0)));
            let card_press = card.interact(interact::press());
            let mut inner = card.layout(()).into_child().ui();
            inner.fit(Fit::exact(Size::new(100.0, 100.0)));
            (card_press, inner.interact(interact::press()))
        });
        (card, inner, scroll_state.offset)
    };
    frame(Input::None);
    frame(Input::None);

    let (card, inner, _) = frame(pointer(Some(1), Down, 50.0, 50.0));
    assert!(inner.active && !card.active);
    let (card, inner, _) = frame(pointer(Some(1), Up, 50.0, 50.0));
    assert!(inner.clicked && !card.clicked);

    frame(pointer(Some(2), Down, 50.0, 50.0));
    let (card, inner, offset) = frame(pointer(Some(2), Move, 50.0, 20.0));
    assert!(inner.deactivated && !inner.active && !card.active && offset > 0.0);
    let (card, inner, _) = frame(pointer(Some(2), Up, 50.0, 20.0));
    assert!(!inner.clicked && !card.clicked);
}

#[test]
fn swipe_to_delete_row_inside_vertical_scroll() {
    for drag_first in [false, true] {
        let mut tree = new_tree();
        let mut scroll_state = scroll::State::<f32>::new();
        let mut time = 0u64;
        let mut frame = |input| {
            time += 16;
            let (press, swipe) = step(&mut tree, Duration::from_millis(time), input, |ui| {
                let scroll = Scroll::new(&mut scroll_state).begin(ui);
                let mut content = scroll.content();
                content.fit(Fit::exact(Size::new(200.0, 1000.0)));
                let mut row = content.layout(()).into_child().ui();
                row.fit(Fit::exact(Size::new(200.0, 100.0)));
                if drag_first {
                    let swipe = row.interact(interact::drag().axis(Axis::Horizontal));
                    (row.interact(interact::press()), swipe)
                } else {
                    let press = row.interact(interact::press());
                    (press, row.interact(interact::drag().axis(Axis::Horizontal)))
                }
            });
            (press, swipe, scroll_state.offset)
        };
        frame(Input::None);
        frame(Input::None);

        assert!(frame(pointer(Some(1), Down, 50.0, 50.0)).0.active);
        let (press, swipe, _) = frame(pointer(Some(1), Up, 50.0, 50.0));
        assert!(press.clicked && !swipe.active);

        frame(pointer(Some(2), Down, 50.0, 50.0));
        let (press, swipe, offset) = frame(pointer(Some(2), Move, 80.0, 50.0));
        assert!(swipe.activated && swipe.active && press.deactivated && !press.active && offset == 0.0);
        let (press, swipe, _) = frame(pointer(Some(2), Up, 80.0, 50.0));
        assert!(!press.clicked && swipe.released);

        frame(pointer(Some(3), Down, 50.0, 50.0));
        let (press, swipe, offset) = frame(pointer(Some(3), Move, 50.0, 20.0));
        assert!(press.deactivated && !press.active && !swipe.active && offset > 0.0);
        let (press, swipe, _) = frame(pointer(Some(3), Up, 50.0, 20.0));
        assert!(!press.clicked && !swipe.active);
    }
}

#[test]
fn focus_follows_presses_taps_and_scroll_captures() {
    let (left, right) = (1000u32, 1001u32);
    let mut tree = new_tree();
    let change_focus = Cell::new(false);
    let clear_focus = Cell::new(false);
    let build = |mut ui: Ui<'_, ()>| {
        if clear_focus.replace(false) {
            ui.clear_focus();
        }
        let mut ui = ui.layout(rect::new());
        let mut l = ui
            .child()
            .key(Scope::ROOT, left)
            .item(Rect::new(0.0, 0.0, 100.0, 200.0))
            .ui();
        let l_focused = l.interact(interact::focus());
        if change_focus.replace(false) {
            let target = l.resolve(Scope::ROOT, right);
            l.node(target).focus();
        }
        drop(l);
        let mut r = ui
            .child()
            .key(Scope::ROOT, right)
            .item(Rect::new(100.0, 0.0, 100.0, 200.0))
            .ui();
        (l_focused, r.interact(interact::focus()))
    };
    let mut next = |input| step(&mut tree, Duration::ZERO, input, build);
    next(Input::None);
    assert_eq!(next(pointer(None, Down, 10.0, 10.0)), (true, false));
    next(pointer(None, Up, 10.0, 10.0));
    change_focus.set(true);
    assert_eq!(next(Input::None), (true, false));
    assert_eq!(next(Input::None), (false, true));
    clear_focus.set(true);
    next(pointer(Some(1), Down, 10.0, 10.0));
    next(pointer(Some(1), Move, 30.0, 10.0));
    assert_eq!(next(pointer(Some(1), Up, 30.0, 10.0)), (true, false));
    next(pointer(Some(1), Down, 110.0, 10.0));
    assert_eq!(next(pointer(Some(1), Up, 110.0, 10.0)), (false, true));

    // focus + press on the same widget inside a vertical scroll
    let mut tree = new_tree();
    let mut scroll_state = scroll::State::<f32>::new();
    let mut time = 0u64;
    let mut frame = |clear, input| {
        time += 16;
        let (press, focused) = step(&mut tree, Duration::from_millis(time), input, |mut ui| {
            if clear {
                ui.clear_focus();
            }
            let scroll = Scroll::new(&mut scroll_state).begin(ui);
            let mut content = scroll.content();
            content.fit(Fit::exact(Size::new(200.0, 1000.0)));
            let mut field = content.layout(()).into_child().ui();
            field.fit(Fit::exact(Size::new(200.0, 200.0)));
            (field.interact(interact::press()), field.interact(interact::focus()))
        });
        (press, focused, scroll_state.is_moving())
    };
    frame(false, Input::None);
    frame(false, Input::None);

    let (press, focused, _) = frame(false, pointer(Some(1), Down, 50.0, 50.0));
    assert!(press.active && !focused);
    let (press, focused, _) = frame(false, pointer(Some(1), Up, 50.0, 50.0));
    assert!(press.clicked && focused);

    // drag and coasting stop must not focus
    frame(true, Input::None);
    assert!(!frame(false, Input::None).1);
    frame(false, pointer(Some(2), Down, 50.0, 150.0));
    frame(false, pointer(Some(2), Move, 50.0, 80.0));
    let (press, focused, moving) = frame(false, pointer(Some(2), Up, 50.0, 80.0));
    assert!(!press.clicked && !focused && moving);
    assert!(frame(false, Input::None).2);
    let (press, focused, moving) = frame(false, pointer(Some(3), Down, 50.0, 50.0));
    assert!(!press.active && !focused && !moving);
    let (press, focused, _) = frame(false, pointer(Some(3), Up, 50.0, 50.0));
    assert!(!press.clicked && !focused);

    let (press, focused, _) = frame(false, pointer(None, Down, 50.0, 50.0));
    assert!(press.active && focused);
    frame(false, pointer(None, Up, 50.0, 50.0));
}

#[test]
fn long_press_and_drag_inside_vertical_scroll() {
    let mut tree = new_tree();
    let mut scroll_state = scroll::State::<f32>::new();
    let delay = 0.5;
    let mut frame = |ms, input| {
        let (press, long, position) = step(&mut tree, Duration::from_millis(ms), input, |ui| {
            let scroll = Scroll::new(&mut scroll_state).begin(ui);
            let mut content = scroll.content();
            content.fit(Fit::exact(Size::new(200.0, 1000.0)));
            let mut item = content.layout(()).into_child().ui();
            item.fit(Fit::exact(Size::new(200.0, 200.0)));
            let press = item.interact(interact::press());
            let long = item.interact(interact::long_press().duration(delay));
            let position = long
                .contact
                .and_then(|id| item.contact(id))
                .map(|contact| contact.position);
            (press, long, position)
        });
        (press, long, position, scroll_state.offset, tree.next_wake())
    };
    frame(0, Input::None);
    frame(0, Input::None);

    // timer captures, cancels press same frame, and subsequent vertical drag moves item instead of scrolling
    let (press, long, _, _, _) = frame(100, pointer(Some(1), Down, 50.0, 100.0));
    assert!(press.active && !long.active);
    assert_eq!(frame(100, Input::None).4, Some(Duration::from_millis(600)));

    let (press, long, _, offset, _) = frame(600, Input::None);
    assert!(long.activated && long.active && press.deactivated && !press.active && offset == 0.0);
    let (_, long, position, offset, _) = frame(616, pointer(Some(1), Move, 50.0, 40.0));
    assert!(long.active && position == Some(Point::new(50.0, 40.0)) && offset == 0.0);
    let (press, long, _, offset, _) = frame(632, pointer(Some(1), Up, 50.0, 40.0));
    assert!(!press.clicked && long.deactivated && long.released && !long.active && offset == 0.0);

    // dragging past slop before the timer lets scroll capture and cancels both
    assert!(frame(700, pointer(Some(2), Down, 50.0, 100.0)).0.active);
    let (press, long, _, offset, _) = frame(750, pointer(Some(2), Move, 50.0, 70.0));
    assert!(press.deactivated && !press.active && !long.active && offset > 0.0);
    let (press, long, _, _, _) = frame(1300, Input::None);
    assert!(!press.active && !long.active);
    frame(1316, pointer(Some(2), Up, 50.0, 70.0));

    // leaving the widget and returning before the deadline disqualifies the long press
    let mut tree = new_tree();
    let mut next = |ms, input| {
        step(&mut tree, Duration::from_millis(ms), input, |mut ui| {
            let long = ui.interact(interact::long_press().duration(delay));
            let press = ui.layout(()).into_child().ui().interact(interact::press());
            (long, press)
        })
    };
    next(0, Input::None);
    assert!(!next(100, pointer(Some(1), Down, 50.0, 50.0)).0.active);
    assert!(!next(200, pointer(Some(1), Move, 250.0, 50.0)).0.active);
    assert!(!next(300, pointer(Some(1), Move, 50.0, 50.0)).0.active);
    assert!(!next(700, Input::None).0.active);
    assert!(!next(716, pointer(Some(1), Up, 50.0, 50.0)).0.active);

    // long press on a parent still fires over a pressable child and cancels the child press
    let (long, press) = next(800, pointer(Some(2), Down, 50.0, 50.0));
    assert!(!long.active && press.active);
    let (long, press) = next(1300, Input::None);
    assert!(long.activated && long.active && press.deactivated && !press.active);
    let (long, press) = next(1316, pointer(Some(2), Up, 50.0, 50.0));
    assert!(long.released && !press.clicked);

    // Ui::contact checks hit against the previous tree so parent sees over == true before building children
    let mut tree = new_tree();
    let mut over = None;
    let mut next = |input| {
        step(&mut tree, Duration::ZERO, input, |mut ui| {
            let press = ui.interact(interact::press());
            over = press.contact.and_then(|id| ui.contact(id)).map(|contact| contact.over);
            ui.layout(()).into_child().insert(());
        })
    };
    next(Input::None);
    next(pointer(Some(1), Down, 50.0, 50.0));
    assert_eq!(over, Some(true));

    // child drag capturing a contact does not leave stale pending state that drops the next long press
    let mut tree = new_tree();
    let mut next = |ms, input| {
        step(&mut tree, Duration::from_millis(ms), input, |mut ui| {
            let long = ui.interact(interact::long_press().duration(delay));
            let drag = ui.layout(()).into_child().ui().interact(interact::drag());
            (long, drag)
        })
    };
    next(0, Input::None);
    next(100, pointer(Some(1), Down, 50.0, 50.0));
    assert!(next(120, pointer(Some(1), Move, 100.0, 50.0)).1.active);
    next(140, pointer(Some(1), Up, 100.0, 50.0));
    next(200, pointer(Some(2), Down, 50.0, 50.0));
    assert!(next(700, Input::None).0.activated);
}

#[test]
fn two_independent_fingers_simultaneously() {
    let mut tree = new_tree();
    let mut scroll_state = scroll::State::<f32>::new();
    let mut time = 0u64;
    let mut frame = |input| {
        time += 16;
        let (drag_a, press_b) = step(&mut tree, Duration::from_millis(time), input, |ui| {
            let mut root = ui.layout(rect::new());
            let drag_a = root
                .child()
                .key(Scope::ROOT, 1u8)
                .item(Rect::new(0.0, 0.0, 100.0, 200.0))
                .ui()
                .interact(interact::drag());
            let right = root
                .child()
                .key(Scope::ROOT, 2u8)
                .item(Rect::new(100.0, 0.0, 100.0, 200.0))
                .ui();
            let scroll = Scroll::new(&mut scroll_state).begin(right);
            let mut content = scroll.content();
            content.fit(Fit::exact(Size::new(100.0, 1000.0)));
            (drag_a, content.layout(()).into_child().ui().interact(interact::press()))
        });
        (drag_a, press_b, scroll_state.offset)
    };
    frame(Input::None);
    frame(Input::None);

    frame(pointer(Some(1), Down, 20.0, 50.0));
    let (drag_a, press_b, offset) = frame(pointer(Some(1), Move, 60.0, 50.0));
    assert!(drag_a.active && !press_b.active && offset == 0.0);

    let (drag_a, press_b, _) = frame(pointer(Some(2), Down, 150.0, 50.0));
    assert!(drag_a.active && press_b.active);
    let (drag_a, press_b, _) = frame(pointer(Some(2), Up, 150.0, 50.0));
    assert!(drag_a.active && press_b.clicked);

    frame(pointer(Some(3), Down, 150.0, 100.0));
    let (drag_a, press_b, offset) = frame(pointer(Some(3), Move, 150.0, 60.0));
    assert!(drag_a.active && !press_b.active && offset > 0.0);
    let (drag_a, _, _) = frame(pointer(Some(1), Move, 70.0, 50.0));
    assert!(drag_a.active && drag_a.delta == Point::new(10.0, 0.0));
    frame(pointer(Some(1), Up, 70.0, 50.0));
    frame(pointer(Some(3), Up, 150.0, 60.0));
}

#[test]
fn pinch_over_button_reentry_and_after_child_drag() {
    let mut tree = new_tree();
    let mut frame = |input| {
        step(&mut tree, Duration::ZERO, input, |mut ui| {
            let pinch = ui.interact(Pinch);
            let press = ui.layout(()).into_child().ui().interact(interact::press());
            (pinch, press)
        })
    };
    frame(Input::None);

    let (pinch, press) = frame(pointer(Some(1), Down, 50.0, 50.0));
    assert!(pinch.is_none() && press.active && press.activated);
    let (pinch, press) = frame(pointer(Some(2), Down, 80.0, 50.0));
    assert_eq!(pinch, Some(30.0));
    assert!(press.deactivated && !press.active && !press.clicked);
    assert_eq!(frame(pointer(Some(2), Move, 110.0, 50.0)).0, Some(60.0));
    let (pinch, press) = frame(pointer(Some(1), Up, 50.0, 50.0));
    assert_eq!(pinch, None);
    assert!(!press.clicked);
    // a third finger resumes pinching with the lingering captured finger
    let (pinch, press) = frame(pointer(Some(3), Down, 150.0, 50.0));
    assert_eq!(pinch, Some(40.0));
    assert!(!press.active);
    frame(pointer(Some(2), Up, 110.0, 50.0));
    frame(pointer(Some(3), Up, 150.0, 50.0));

    // pinch arriving after child drag already captured finger 1 does not steal it
    let mut tree = new_tree();
    let mut frame = |input| {
        step(&mut tree, Duration::ZERO, input, |mut ui| {
            let pinch = ui.interact(Pinch);
            let drag = ui.layout(()).into_child().ui().interact(interact::drag());
            (pinch, drag)
        })
    };
    frame(Input::None);
    frame(pointer(Some(1), Down, 50.0, 50.0));
    let (pinch, drag) = frame(pointer(Some(1), Move, 80.0, 50.0));
    assert!(pinch.is_none() && drag.activated && drag.active);
    let (pinch, drag) = frame(pointer(Some(2), Down, 100.0, 50.0));
    assert!(pinch.is_none() && drag.active);
    let (pinch, drag) = frame(pointer(Some(1), Move, 95.0, 50.0));
    assert!(pinch.is_none() && drag.active && drag.delta == Point::new(15.0, 0.0));
    frame(pointer(Some(1), Up, 95.0, 50.0));
    frame(pointer(Some(2), Up, 100.0, 50.0));
}

#[test]
fn continuous_scroll_lifecycle_and_reordering() {
    // zero delta endings stay with the owner even outside its bounds, and cancellations end capture
    for horizontal in [true, false] {
        let mut tree = new_tree();
        let mut next = |input| {
            step(&mut tree, Duration::ZERO, input, |mut ui| {
                ui.interact(interact::scroll())
            })
        };
        next(Input::None);
        let held = interact::scroll::Response {
            active: true,
            continuous: true,
            ..Default::default()
        };
        let ended = interact::scroll::Response {
            deactivated: true,
            released: true,
            continuous: true,
            ..Default::default()
        };
        for (phase, expected, after) in [
            (
                ScrollPhase::Started,
                interact::scroll::Response {
                    activated: true,
                    ..held
                },
                held,
            ),
            (ScrollPhase::Moved, held, held),
            (ScrollPhase::Ended, ended, interact::scroll::Response::default()),
        ] {
            let delta = if phase == ScrollPhase::Ended {
                Point::ZERO
            } else if horizontal {
                Point::new(0.5, -0.25)
            } else {
                Point::new(0.25, -0.5)
            };
            let pos = if phase == ScrollPhase::Ended {
                Point::new(300.0, 300.0)
            } else {
                Point::new(10.0, 10.0)
            };
            assert_eq!(
                next(wheel(pos, delta, true, phase)),
                interact::scroll::Response { delta, ..expected }
            );
            assert_eq!(next(Input::None), after);
        }
        for global in [false, true] {
            let delta = Point::new(if horizontal { 0.5 } else { 0.0 }, if horizontal { 0.0 } else { 0.5 });
            next(wheel(Point::new(10.0, 10.0), delta, true, ScrollPhase::Started));
            let cancel = if global {
                Input::Cancel
            } else {
                wheel(Point::new(300.0, 300.0), Point::ZERO, true, ScrollPhase::Cancelled)
            };
            let cancelled = next(cancel);
            assert!(cancelled.deactivated && !cancelled.released && !cancelled.active);
        }
    }

    // uncaptured scroll follows reordered nodes, and a new sequence ends the held one
    let mut tree = new_tree();
    let order = Cell::new([0u32, 1]);
    let build = |mut ui: Ui<'_, ()>| {
        let responses = [0u32, 1].map(|key| {
            let id = ui.resolve(Scope::ROOT, key);
            ui.node(id).interact(interact::scroll())
        });
        let mut root = ui.layout(rect::new());
        for id in order.get() {
            root.child()
                .key(Scope::ROOT, id)
                .item(Rect::new(id as f32 * 100.0, 0.0, 100.0, 200.0))
                .insert(());
        }
        responses
    };
    let mut next = |input| step(&mut tree, Duration::ZERO, input, build);
    next(Input::None);
    assert_eq!(
        next(wheel(Point::new(10.0, 10.0), Point::ZERO, true, ScrollPhase::Started)),
        [interact::scroll::Response::default(); 2]
    );
    order.set([1, 0]);
    next(Input::None);
    let [left, right] = next(wheel(
        Point::new(10.0, 10.0),
        Point::new(0.0, 5.0),
        true,
        ScrollPhase::Moved,
    ));
    assert!(left.activated && left.active && left.delta == Point::new(0.0, 5.0));
    assert_eq!(right, interact::scroll::Response::default());
    let [left, right] = next(wheel(
        Point::new(110.0, 10.0),
        Point::new(0.0, 5.0),
        true,
        ScrollPhase::Started,
    ));
    assert!(left.deactivated && !left.released && !left.active);
    assert!(right.activated && right.active);

    // removed named owner is cancelled
    for phase in [
        None,
        Some(ScrollPhase::Moved),
        Some(ScrollPhase::Ended),
        Some(ScrollPhase::Started),
    ] {
        let mut tree = new_tree();
        let mounted = Cell::new(true);
        let build = |mut ui: Ui<'_, ()>| {
            let owner = ui.resolve(Scope::ROOT, 1000u32);
            let response = ui.node(owner).interact(interact::scroll());
            let mut root = ui.layout(());
            if mounted.get() {
                root.child().key(Scope::ROOT, 1000u32).insert(());
            }
            response
        };
        let mut next = |input| step(&mut tree, Duration::ZERO, input, build);
        next(Input::None);
        assert!(
            next(wheel(
                Point::new(10.0, 10.0),
                Point::new(0.0, 5.0),
                true,
                ScrollPhase::Started
            ))
            .active
        );
        mounted.set(false);
        next(Input::None);
        assert_eq!(
            next(phase.map_or(Input::None, |p| wheel(
                Point::new(10.0, 10.0),
                Point::new(0.0, 5.0),
                true,
                p
            ))),
            interact::scroll::Response {
                deactivated: true,
                continuous: true,
                ..Default::default()
            }
        );
        assert_eq!(next(Input::None), interact::scroll::Response::default());
        assert_eq!(
            next(wheel(
                Point::new(10.0, 10.0),
                Point::new(0.0, 5.0),
                true,
                ScrollPhase::Ended
            )),
            interact::scroll::Response::default()
        );
        mounted.set(true);
        next(Input::None);
        let restarted = next(wheel(
            Point::new(10.0, 10.0),
            Point::new(0.0, 5.0),
            true,
            ScrollPhase::Started,
        ));
        assert!(restarted.activated && restarted.active);
    }
}

#[test]
fn fling_velocity() {
    let mut tree = new_tree();
    let mut next = |millis, input| {
        step(&mut tree, Duration::from_millis(millis), input, |mut ui: Ui<'_, ()>| {
            ui.interact(interact::fling().axis(Axis::Horizontal))
        })
    };
    let touch = |id, phase, x| pointer(Some(id), phase, x, 10.0);

    next(0, Input::None);
    // steady drag, same timestamp batch, and release preserve velocity
    next(0, touch(1, Down, 10.0));
    let moved = next(16, touch(1, Move, 26.0));
    assert!(moved.activated && (moved.velocity.x - 1000.0).abs() < 1.0);
    next(32, touch(1, Move, 34.0));
    next(32, touch(1, Move, 42.0));
    let released = next(40, touch(1, Up, 42.0));
    assert!(released.released && released.velocity.x > 900.0 && released.velocity.y == 0.0);

    // pausing zeroes velocity and a flick after holding recovers
    next(100, touch(2, Down, 10.0));
    next(116, touch(2, Move, 26.0));
    assert_eq!(next(220, Input::None).velocity, Point::ZERO);
    let resumed = next(236, touch(2, Move, 42.0));
    assert!((resumed.velocity.x - 1000.0).abs() < 1.0);
    assert_eq!(next(340, touch(2, Up, 42.0)).velocity, Point::ZERO);

    // cancel zeroes velocity
    next(400, touch(3, Down, 10.0));
    next(416, touch(3, Move, 26.0));
    let cancelled = next(420, Input::Cancel);
    assert!(cancelled.deactivated && !cancelled.released && cancelled.velocity == Point::ZERO);
}
