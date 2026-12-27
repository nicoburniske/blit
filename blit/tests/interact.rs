use blit::{
    KeyRoute,
    input::{Key, KeyInput},
};

use super::*;

#[test]
fn keyboard_routes_by_tier_and_call_site() {
    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let focused = Cell::new(None);
    let extra_global = Cell::new(false);
    let build = |mut ui: Ui<'_>| {
        if let Some(key) = focused.get() {
            let target = ui.resolve(Scope::ROOT, key);
            ui.node(target).focus();
        } else {
            ui.clear_focus();
        }
        // prepending a conditional call on the same node must not steal another call's event
        let extra = extra_global
            .get()
            .then(|| ui.keyboard(KeyRoute::Global, "z"))
            .flatten()
            .map(|_| "extra");
        let shortcut = ui
            .keyboard(KeyRoute::Global, Modifiers::CONTROL | Key::Character('s'))
            .map(|_| "save");
        let global = ui.keyboard(KeyRoute::Global, ..).map(|_| "global");
        let mut root = ui.layout(Overlay);
        let mut branch = root.child().key(Scope::ROOT, 1).ui();
        let bubble = branch.keyboard(KeyRoute::Bubble, ..).map(|_| "bubble");
        let leaf = branch
            .layout(Overlay)
            .child()
            .key(Scope::ROOT, 2)
            .ui()
            .keyboard(KeyRoute::Focused, "a")
            .map(|_| "leaf");
        let mut handled = [extra, shortcut, global, bubble, leaf].into_iter().flatten();
        let winner = handled.next();
        assert_eq!(handled.next(), None, "input was handled more than once");
        winner
    };
    assert_eq!(render(&mut tree, &mut context, build), None);
    let mut next = |input| render_inputs(&mut tree, &mut context, Duration::ZERO, [input], build);
    assert_eq!(next(Input::Text("x".into())), Some("global"));
    assert_eq!(
        next(Input::Key(KeyInput {
            modifiers: Modifiers::CONTROL,
            ..KeyInput::new(Key::Character('s'))
        })),
        Some("save")
    );
    // flipping the conditional call on the same frame still delivers to the winning call site
    extra_global.set(true);
    assert_eq!(next(Input::Text("x".into())), Some("global"));
    assert_eq!(next(Input::Text("z".into())), Some("extra"));
    // focused leaf claims matched input, unmatched bubbles to parent
    focused.set(Some(2));
    next(Input::None);
    assert_eq!(next(Input::Text("a".into())), Some("leaf"));
    assert_eq!(next(Input::Text("x".into())), Some("bubble"));
    assert_eq!(next(Input::MouseLeave), None);
}

#[test]
fn keyboard_respects_moved_floor_and_pointer_hits() {
    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let build = |mut ui: Ui<'_>| {
        let bg_bubble = ui.keyboard(KeyRoute::Bubble, ..).map(|_| "bg");
        let mut root = ui.layout(Overlay);
        let hovered = {
            let mut under = root.child().ui();
            under.constrain(Constraints::tight(Size::uniform(100.0)));
            under.interact(Hover)
        };
        // keyboard-only overlay node does not block pointer hits underneath
        let mut key_only = root.child().key(Scope::ROOT, 1).ui();
        key_only
            .constrain(Constraints::tight(Size::uniform(100.0)))
            .parent(Id::ROOT)
            .z_index(1);
        key_only.focus();
        let moved_key = key_only
            .keyboard(KeyRoute::Focused, [Key::Enter, Key::Tab])
            .map(|_| "moved");
        (hovered, bg_bubble.or(moved_key))
    };
    render(&mut tree, &mut context, build);
    let mut next = |input| render_inputs(&mut tree, &mut context, Duration::ZERO, [input], build);
    assert!(
        next(Input::MouseMove {
            position: Point::new(50.0, 50.0),
            modifiers: Modifiers::NONE,
        })
        .0,
        "keyboard-only node blocked pointer hover"
    );
    // unmatched key in moved node does not bubble past its floor to root
    assert_eq!(next(Input::Key(KeyInput::new(Key::Escape))).1, None);
    assert_eq!(next(Input::Key(KeyInput::new(Key::Enter))).1, Some("moved"));
}

/// whether the pointer is over this widget
#[derive(Clone, Copy)]
struct Hover;

impl<C: Context> Interact<C> for Hover {
    type State = ();
    type Response = bool;

    fn update(&self, _: &mut (), cx: &mut InteractCx<'_, C::Scalar>) -> bool {
        cx.hovered()
    }
}

/// captures a contact as it ends, reporting whether this slot captured it
#[derive(Clone, Copy)]
struct CaptureEnded;

impl<C: Context> Interact<C> for CaptureEnded {
    type State = ();
    type Response = bool;

    fn update(&self, _: &mut (), cx: &mut InteractCx<'_, C::Scalar>) -> bool {
        cx.contacts().any(|contact| contact.phase == Ended && contact.owned)
    }

    fn capture(&self, _: &mut (), cx: &mut CaptureCx<'_, C::Scalar>) {
        for contact in cx.contacts() {
            if contact.phase == Ended {
                cx.capture(contact.id);
            }
        }
    }
}

/// scrolling over this widget, holding its sequence
#[derive(Clone, Copy)]
struct Wheel;

impl<C: Context> Interact<C> for Wheel {
    type State = ();
    type Response = Option<Point<f32>>;

    fn update(&self, _: &mut (), cx: &mut InteractCx<'_, C::Scalar>) -> Option<Point<f32>> {
        let event = cx.scroll()?;
        cx.capture_scroll();
        Some(event.delta)
    }
}

/// captures two contacts and reports their distance
#[derive(Clone, Copy)]
struct Pinch;

impl<C: Context<Scalar = f32>> Interact<C> for Pinch {
    type State = ();
    type Response = Option<f32>;

    fn update(&self, _: &mut (), cx: &mut InteractCx<'_, f32>) -> Option<f32> {
        let mut owned = cx.contacts().filter(|contact| contact.owned);
        let [a, b] = [owned.next()?, owned.next()?];
        if a.phase == Cancelled || b.phase == Cancelled {
            return None;
        }
        Some((b.position.x - a.position.x).hypot(b.position.y - a.position.y))
    }

    fn capture(&self, _: &mut (), cx: &mut CaptureCx<'_, f32>) {
        let mut pending = cx.contacts();
        let (Some(a), Some(b)) = (pending.next(), pending.next()) else {
            return;
        };
        if a.phase == Cancelled || b.phase == Cancelled {
            return;
        }
        cx.capture(a.id);
        cx.capture(b.id);
    }
}

#[test]
fn new_kind_gets_geometry_after_layout() {
    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let added = Cell::new(false);
    let build = |mut ui: Ui<'_>| {
        ui.interact(WATCH);
        added.get() && ui.interact(Hover)
    };
    render_inputs(
        &mut tree,
        &mut context,
        Duration::ZERO,
        [pointer(None, Move, [10.0, 10.0])],
        &build,
    );
    // the app changes state and asks for a frame
    added.set(true);
    tree.request_frame();
    assert!(!render(&mut tree, &mut context, &build));
    assert!(render(&mut tree, &mut context, &build));
    assert_eq!(tree.next_wake(), None);
}

#[test]
fn gesture_sees_independent_contacts() {
    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let build = |mut ui: Ui<'_>| ui.interact(WATCH).map(|seen| seen.map(|(contact, _)| contact));
    render(&mut tree, &mut context, &build);
    let mut step = |input| render_inputs(&mut tree, &mut context, Duration::ZERO, [input], &build);
    step(pointer(Some(1), Down, [10.0, 10.0]));
    step(pointer(Some(2), Down, [20.0, 10.0]));
    let [first, second] = step(pointer(Some(1), Move, [15.0, 10.0])).map(Option::unwrap);
    assert_eq!(first.source, ContactSource::Touch(1));
    assert_eq!(second.source, ContactSource::Touch(2));
    assert_eq!(first.delta, Point::new(5.0, 0.0));
    assert_eq!(second.phase, Held);
    let [ended, held] = step(pointer(Some(1), Up, [17.0, 10.0])).map(Option::unwrap);
    assert_eq!((ended.phase, ended.delta), (Ended, Point::new(2.0, 0.0)));
    assert_eq!(held.id, second.id);
    assert_eq!(step(Input::None), [Some(held), None]);
}

#[test]
fn deepest_gesture_captures_first() {
    let child_key = 1000;
    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let build = |mut ui: Ui<'_>| {
        // requested out of preorder and before the child node exists
        let child_id = ui.resolve(Scope::ROOT, child_key);
        let child = ui.node(child_id).interact(CAPTURE)[0];
        let parent = ui.interact(CAPTURE)[0];
        let mut root = ui.layout(Overlay);
        root.child()
            .key(Scope::ROOT, child_key)
            .insert(Fill('C', Size::uniform(200.0)));
        (parent, child)
    };
    render(&mut tree, &mut context, &build);
    let down = pointer(Some(1), Down, [10.0, 10.0]);
    let (parent, child) = render_inputs(&mut tree, &mut context, Duration::ZERO, [down], &build);
    assert_eq!(parent, None);
    assert!(child.unwrap().1);
}

#[test]
fn gestures_on_one_widget_own_captures_separately() {
    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let build = |mut ui: Ui<'_>| {
        let watch = ui.interact(WATCH)[0];
        let pinch = ui.interact(Pinch);
        (watch, pinch)
    };
    render(&mut tree, &mut context, &build);
    let mut step = |input| render_inputs(&mut tree, &mut context, Duration::ZERO, [input], &build);
    assert!(step(pointer(Some(1), Down, [10.0, 10.0])).0.is_some());
    // once pinch captures both fingers, the sibling slot on the same widget stops seeing them
    assert_eq!(step(pointer(Some(2), Down, [20.0, 10.0])), (None, Some(10.0)));
    assert_eq!(step(pointer(Some(1), Move, [0.0, 10.0])), (None, Some(20.0)));
}

#[test]
fn unmounted_owner_retires_contact() {
    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let mounted = Cell::new(true);
    let build = |mut ui: Ui<'_>| {
        let root = ui.interact(WATCH)[0];
        let mut layout = ui.layout(Overlay);
        let owned = mounted.get().then(|| {
            let mut child = layout.child().ui();
            child.insert(Fill('B', Size::uniform(200.0)));
            child.interact(CAPTURE)[0]
        });
        (root, owned.flatten())
    };
    render(&mut tree, &mut context, &build);
    let mut step = |input| render_inputs(&mut tree, &mut context, Duration::ZERO, [input], &build);
    let (root, owned) = step(pointer(Some(1), Down, [10.0, 10.0]));
    assert!(root.is_none() && owned.unwrap().1);
    mounted.set(false);
    step(Input::None);
    assert_eq!(step(pointer(Some(1), Move, [30.0, 10.0])), (None, None));
}

#[test]
fn gesture_state_lives_while_requested() {
    // larger than any inline limit
    #[derive(Clone, Copy)]
    struct Count;

    impl<C: Context<Scalar = f32>> Interact<C> for Count {
        type State = [u64; 32];
        type Response = u64;

        fn update(&self, count: &mut [u64; 32], cx: &mut InteractCx<'_, f32>) -> u64 {
            count[31] += 1;
            cx.wake_at(Duration::from_secs(1));
            count[31]
        }
    }

    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let rows = Cell::new((0, 3));
    let build = |ui: Ui<'_>| {
        let mut root = ui.layout(Overlay);
        let mut updates = [None; 4];
        let (start, end) = rows.get();
        for (row, updates) in updates.iter_mut().enumerate().take(end).skip(start) {
            let mut child = root.child().key(Scope::ROOT, row).ui();
            child.interact(Hover);
            *updates = Some(child.interact(Count));
        }
        updates
    };
    let mut step = || render(&mut tree, &mut context, &build);
    assert_eq!(step(), [Some(1), Some(1), Some(1), None]);
    assert_eq!(step(), [Some(2), Some(2), Some(2), None]);
    rows.set((1, 4));
    assert_eq!(step(), [None, Some(3), Some(3), Some(1)]);
    // row 0 returns in a recycled cell with fresh state
    rows.set((0, 3));
    assert_eq!(step(), [Some(1), Some(4), Some(4), None]);
    assert_eq!(tree.next_wake(), Some(Duration::from_secs(1)));
    rows.set((0, 0));
    render(&mut tree, &mut context, &build);
    render(&mut tree, &mut context, &build);
    assert_eq!(tree.next_wake(), None);
}

#[test]
fn named_kinds_follow_reordered_nodes() {
    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let order = Cell::new([Some(0), Some(1), Some(2)]);
    let build = |mut ui: Ui<'_>| {
        let responses = [0, 1, 2].map(|key| {
            let id = ui.resolve(Scope::ROOT, key);
            let pressed = ui.node(id).interact(WATCH)[0].is_some_and(|(contact, _)| contact.phase == Started);
            (ui.node(id).interact(Hover), pressed)
        });
        let mut root = ui.layout(Rects);
        for (index, id) in order.get().into_iter().enumerate() {
            if let Some(id) = id {
                root.child()
                    .key(Scope::ROOT, id)
                    .item(Rect::new(index as f32 * 50.0, 0.0, 50.0, 100.0))
                    .insert(());
            }
        }
        responses
    };
    for nodes in [
        [Some(0), Some(1), Some(2)],
        [Some(2), Some(0), None],
        [Some(1), Some(2), Some(0)],
    ] {
        order.set(nodes);
        render(&mut tree, &mut context, &build);
        let responses = render_inputs(
            &mut tree,
            &mut context,
            Duration::ZERO,
            [pointer(None, Down, [5.0, 5.0])],
            &build,
        );
        let hovered = nodes[0].unwrap();
        assert_eq!(responses, [0, 1, 2].map(|id| (id == hovered, id == hovered)));
    }
}

#[test]
fn kind_order_follows_requests() {
    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let capture_first = Cell::new(true);
    let build = |mut ui: Ui<'_>| {
        let watch = Watch(|contact| contact.phase == Ended);
        if capture_first.get() {
            let won = ui.interact(CaptureEnded);
            ui.interact(watch);
            won
        } else {
            ui.interact(watch);
            ui.interact(CaptureEnded)
        }
    };
    for first in [true, false] {
        capture_first.set(first);
        render(&mut tree, &mut context, &build);
        let won = render_inputs(
            &mut tree,
            &mut context,
            Duration::ZERO,
            [pointer(Some(1), Down, [10.0, 10.0]), pointer(Some(1), Up, [10.0, 10.0])],
            &build,
        );
        assert_eq!(won, first);
    }
}

#[test]
fn kind_requested_twice_keeps_one_slot() {
    static UPDATES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    #[derive(Clone, Copy)]
    struct Count;

    impl<C: Context<Scalar = f32>> Interact<C> for Count {
        type State = ();
        type Response = ();

        fn update(&self, _: &mut (), _: &mut InteractCx<'_, f32>) {
            UPDATES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let build = |ui: Ui<'_>| {
        let mut root = ui.layout(Overlay);
        for id in 0..64 {
            let mut child = root.child().key(Scope::ROOT, id).ui();
            child.interact(Count);
            child.interact(Count);
        }
        for key in 0..64 {
            let id = root.resolve(Scope::ROOT, key);
            root.node(id).interact(Count);
        }
    };
    for _ in 0..3 {
        UPDATES.store(0, std::sync::atomic::Ordering::Relaxed);
        render(&mut tree, &mut context, &build);
        assert_eq!(UPDATES.load(std::sync::atomic::Ordering::Relaxed), 64);
    }
}

#[test]
fn tapping_unregistered_background_clears_focus() {
    let field = 1001;
    for id in [None, Some(1)] {
        let (mut tree, mut context) = tree(Size::uniform(200.0));
        let focus = Cell::new(true);
        let build = |mut ui: Ui<'_>| {
            if focus.replace(false) {
                let target = ui.resolve(Scope::ROOT, field);
                ui.node(target).focus();
            }
            let mut root = ui.layout(Rects);
            let mut field = root
                .child()
                .key(Scope::ROOT, field)
                .item(Rect::new(0.0, 0.0, 100.0, 200.0))
                .ui();
            field.interact(WATCH);
            field.focused()
        };
        // programmatic focus shows from the next build
        assert!(!render(&mut tree, &mut context, &build));
        assert!(render(&mut tree, &mut context, &build));
        let mut step = |input| render_inputs(&mut tree, &mut context, Duration::ZERO, [input], &build);
        // mouse clears focus on press and touch on release
        assert_eq!(step(pointer(id, Down, [150.0, 10.0])), id.is_some());
        assert!(!step(pointer(id, Up, [150.0, 10.0])));
    }
}

#[test]
fn clipping() {
    let (mut tree, mut context) = tree(Size::new(5.0, 1.0));
    let build = |ui: Ui<'_>| {
        let mut root = ui.layout(Overlay);
        let mut outer = root.child().layout(Fixed(Size::new(3.0, 1.0)));
        outer.clip();
        let mut child = outer.child().ui();
        let seen = child.interact(WATCH)[0].is_some();
        let wheel = child.interact(Wheel);
        child.insert(Fill('C', Size::new(5.0, 1.0)));
        (seen, wheel)
    };
    render(&mut tree, &mut context, &build);
    for (phase, x, inside) in [(Down, 4.5, false), (Up, 4.5, false), (Down, 2.5, true)] {
        let (seen, _) = render_inputs(
            &mut tree,
            &mut context,
            Duration::ZERO,
            [pointer(None, phase, [x, 0.5])],
            &build,
        );
        assert_eq!(seen, inside);
    }
    let (seen, wheel) = render_inputs(
        &mut tree,
        &mut context,
        Duration::ZERO,
        [Input::Scroll {
            position: Point::new(2.5, 0.5),
            delta: Point::new(0.0, 1.0),
            continuous: false,
            phase: ScrollPhase::Moved,
            modifiers: Modifiers::NONE,
        }],
        &build,
    );
    assert!(seen && wheel.is_some_and(|delta| delta != Point::ZERO));
}

#[test]
fn rounded_clip() {
    let (mut tree, mut context) = tree(Size::uniform(4.0));
    let rect = Rect::new(0.0, 0.0, 4.0, 4.0);
    let child = Rect::new(3.0, 3.0, 1.0, 1.0);
    // full radii round every corner, a single radius leaves the bottom right square
    for (radius, square) in [(Corners::all(2.0), false), (Corners::new().top_left(2.0), true)] {
        let build = |ui: Ui<'_>| {
            let mut root = ui.layout(Rects);
            root.clip_rounded(radius);
            let mut child = root.child().item(child).ui();
            child.clip().insert(Fill('C', Size::uniform(1.0)));
            child.interact(WATCH)[0].is_some()
        };
        render(&mut tree, &mut context, &build);
        assert_eq!(
            context.commands,
            [PushClip(rect), PushClip(child), Paint('C', child), PopClip, PopClip]
        );
        for (position, inside) in [([3.1, 3.1], true), ([3.9, 3.9], square)] {
            let seen = render_inputs(
                &mut tree,
                &mut context,
                Duration::ZERO,
                [pointer(None, Down, position), pointer(None, Up, position)],
                &build,
            );
            assert_eq!(seen, inside);
        }
    }
}

#[test]
fn input_settles_against_its_layout() {
    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let offset = Cell::new(0.0);
    let build = |ui: Ui<'_>| {
        // scrolling moves the row under a still pointer
        if matches!(ui.input(), Input::Scroll { .. }) {
            offset.set(100.0);
        }
        let mut root = ui.layout(Rects);
        let mut row = root.child().item(Rect::new(offset.get(), 0.0, 100.0, 200.0)).ui();
        row.interact(Hover)
    };
    render(&mut tree, &mut context, &build);
    let scroll = Input::Scroll {
        position: Point::new(150.0, 10.0),
        delta: Point::new(0.0, 1.0),
        modifiers: Modifiers::NONE,
        continuous: false,
        phase: ScrollPhase::Moved,
    };
    // the scrolled build still sees the layout from before it
    assert!(!render_inputs(
        &mut tree,
        &mut context,
        Duration::ZERO,
        [scroll],
        &build
    ));
    assert_eq!(tree.next_wake(), Some(Duration::ZERO));
    assert!(render(&mut tree, &mut context, &build));
    assert_eq!(tree.next_wake(), None);
}

#[test]
fn removed_scroll_owner_keeps_its_sequence() {
    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let owner = Cell::new(1100);
    let build = |ui: Ui<'_>| {
        let mut root = ui.layout(Overlay);
        let mut list = root.child().key(Scope::ROOT, owner.get()).ui();
        list.insert(Fill('L', Size::uniform(200.0)));
        list.interact(Wheel)
    };
    render(&mut tree, &mut context, &build);
    let mut scroll = |phase| {
        let input = Input::Scroll {
            position: Point::new(10.0, 10.0),
            delta: Point::new(0.0, 1.0),
            continuous: true,
            phase,
            modifiers: Modifiers::NONE,
        };
        render_inputs(&mut tree, &mut context, Duration::ZERO, [input], &build)
    };
    assert!(scroll(ScrollPhase::Started).is_some());
    // another widget takes the owner's node while the gesture continues
    owner.set(1101);
    assert_eq!(scroll(ScrollPhase::Moved), None);
    assert_eq!(scroll(ScrollPhase::Moved), None);
    assert!(scroll(ScrollPhase::Started).is_some());
}

#[test]
fn focus_within_reads_the_previous_layout() {
    let (mut tree, mut context) = tree(Size::uniform(100.0));
    let focus = Cell::new(false);
    let moved = Cell::new(false);
    let child = Cell::new(None);
    let seen = Cell::new(None);
    let build = |ui: Ui<'_>| {
        let mut root = ui.layout(Rects);
        let mut list = root.child().item(Rect::new(0.0, 0.0, 100.0, 100.0)).layout(Rects);
        // before any child is built
        seen.set(list.focus_within());
        let mut field = list.child().item(Rect::new(0.0, 0.0, 10.0, 10.0)).ui();
        if moved.get() {
            field.parent(Id::ROOT);
        }
        field.interact(WATCH);
        child.set(Some(field.id()));
        if focus.get() {
            field.focus();
        }
    };
    render(&mut tree, &mut context, &build);
    focus.set(true);
    render(&mut tree, &mut context, &build);
    focus.set(false);
    render(&mut tree, &mut context, &build);
    assert!(seen.get().is_some() && seen.get() == child.get());
    moved.set(true);
    render(&mut tree, &mut context, &build);
    render(&mut tree, &mut context, &build);
    assert_eq!(seen.get(), None);
}

#[test]
fn focused_descendant_scrolls_into_view() {
    let (mut tree, mut context) = tree(Size::uniform(100.0));
    let offset = Cell::new(0.0);
    let request = Cell::new(None);
    let last = Cell::new(None);
    // a list scrolls its focused field into view once whenever focus moves to it
    let build = |ui: Ui<'_>| {
        let mut list = ui.layout(Rects);
        for index in 0..10 {
            let y = index as f32 * 30.0 - offset.get();
            let mut field = list
                .child()
                .key(Scope::ROOT, index)
                .item(Rect::new(0.0, y, 100.0, 30.0))
                .ui();
            field.interact(WATCH);
            if request.get() == Some(index) {
                field.focus();
            }
        }
        let focus = list.focus_within();
        if focus != last.replace(focus)
            && let Some(area) = focus.and_then(|id| list.node(id).area())
        {
            let below = area.y + area.height - 100.0;
            offset.set(offset.get() + below.max(0.0) + area.y.min(0.0));
        }
    };
    // the user scrolls first, which a focus that stays put must not undo
    for (scrolled, index, expected) in [(0.0, 8, 170.0), (0.0, 1, 0.0), (200.0, 2, 60.0)] {
        offset.set(scrolled);
        render(&mut tree, &mut context, &build);
        assert_eq!(offset.get(), scrolled);
        request.set(Some(index));
        render(&mut tree, &mut context, &build);
        request.set(None);
        render(&mut tree, &mut context, &build);
        assert_eq!(offset.get(), expected);
        render(&mut tree, &mut context, &build);
        let y = index as f32 * 30.0 - expected;
        assert_eq!(
            tree.find(Scope::ROOT, index).and_then(|id| tree.area(id)),
            Some(Rect::new(0.0, y, 100.0, 30.0))
        );
    }
}

#[test]
fn unmounted_target_cancels_pending_contact() {
    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let mounted = Cell::new(true);
    let build = |mut ui: Ui<'_>| {
        let root = ui.interact(WATCH)[0];
        let mut layout = ui.layout(Overlay);
        if mounted.get() {
            let mut child = layout.child().ui();
            child.insert(Fill('B', Size::uniform(200.0)));
            child.interact(WATCH);
        }
        root
    };
    render(&mut tree, &mut context, &build);
    let mut step = |input| render_inputs(&mut tree, &mut context, Duration::ZERO, [input], &build);
    assert!(step(pointer(Some(1), Down, [10.0, 10.0])).is_some());
    mounted.set(false);
    step(Input::None);
    // the ancestor does not inherit the contact
    assert_eq!(step(pointer(Some(1), Move, [30.0, 10.0])), None);
}

#[test]
fn compacting_state_preserves_surviving_interactions() {
    #[derive(Clone, Copy)]
    struct Large(u64);

    impl<C: Context<Scalar = f32>> Interact<C> for Large {
        type State = [u64; 8];
        type Response = (u64, u64);

        fn update(&self, state: &mut [u64; 8], _: &mut InteractCx<'_, f32>) -> (u64, u64) {
            state[0] += 1;
            state[7] = self.0;
            (state[7], state[0])
        }
    }

    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let mut step = |count: usize| {
        render(&mut tree, &mut context, |ui: Ui<'_>| {
            let mut root = ui.layout(Overlay);
            let mut first = (0, 0);
            for index in 0..count {
                let value = root
                    .child()
                    .key(Scope::ROOT, index)
                    .ui()
                    .interact(Large(index as u64 + 10));
                if index == 0 {
                    first = value;
                }
            }
            first
        })
    };

    assert_eq!(step(128), (10, 1));
    // dropping almost all slots triggers compaction while keeping the surviving slot's state
    assert_eq!(step(1), (10, 2));
    assert_eq!(step(1), (10, 3));
    // clearing all slots resets storage cleanly
    assert_eq!(step(0), (0, 0));
    assert_eq!(step(1), (10, 1));
}

#[test]
fn capture_takes_contact_from_descendants_and_ancestors() {
    /// whether a contact is free, capturing pending contacts when set
    #[derive(Clone, Copy)]
    struct Take(bool);

    impl<C: Context> Interact<C> for Take {
        type State = ();
        type Response = bool;

        fn update(&self, _: &mut (), cx: &mut InteractCx<'_, C::Scalar>) -> bool {
            cx.contacts().next().is_some()
        }

        fn capture(&self, _: &mut (), cx: &mut CaptureCx<'_, C::Scalar>) {
            if !self.0 {
                return;
            }
            for contact in cx.contacts() {
                cx.capture(contact.id);
            }
        }
    }

    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let takes = Cell::new([false; 2]);
    // free contacts of the outer, middle and inner widgets
    let build = |mut ui: Ui<'_>| {
        let outer = ui.interact(Take(false));
        let mut layout = ui.layout(Overlay);
        let mut middle = layout.child().ui();
        let between = middle.interact(Take(takes.get()[0]));
        let mut layout = middle.layout(Overlay);
        let mut inner = layout.child().ui();
        let within = inner.interact(Take(takes.get()[1]));
        inner.insert(Fill('B', Size::uniform(200.0)));
        [outer, between, within]
    };
    render(&mut tree, &mut context, &build);
    let mut step = |input| render_inputs(&mut tree, &mut context, Duration::ZERO, [input], &build);
    for (touch, taking, down, moved) in [
        (1, [false, false], [true, true, true], [true, true, true]),
        // middle capturing removes the contact from both descendants and ancestors
        (2, [true, false], [false, true, false], [false, true, false]),
        // the innermost widget to capture wins
        (3, [true, true], [false, false, true], [false, false, true]),
    ] {
        takes.set(taking);
        step(Input::None);
        assert_eq!(step(pointer(Some(touch), Down, [10.0, 10.0])), down);
        assert_eq!(step(pointer(Some(touch), Move, [30.0, 10.0])), moved);
        step(pointer(Some(touch), Up, [30.0, 10.0]));
    }
}

#[test]
fn focus_change_during_settle_requests_another_frame() {
    let (mut tree, mut context) = tree(Size::uniform(200.0));
    let focus = Cell::new(false);
    let build = |mut ui: Ui<'_>| {
        if focus.replace(false) {
            ui.focus();
        }
        ui.focused()
    };
    assert!(!render(&mut tree, &mut context, &build));
    assert_eq!(tree.next_wake(), Some(Duration::ZERO));
    focus.set(true);
    assert!(!render(&mut tree, &mut context, &build));
    assert_eq!(tree.next_wake(), Some(Duration::ZERO));
    assert!(render(&mut tree, &mut context, &build));
    assert_eq!(tree.next_wake(), None);
}
