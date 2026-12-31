use std::time::Duration;

use blit::{
    Axis, Constraints, Easing, Fit, Rect, Scope, Size, Slop, Tree, Tween,
    input::{Input, TouchPhase},
};
use blit_widget::{ScrollList, interact, layout::flex, scroll_list};

use super::{pointer, step};

#[test]
fn shrinking_anchor_keeps_the_window_bounded() {
    for count in [Some(1_000_000), None] {
        let mut tree = Tree::new(Size::new(80.0, 50.0));
        let mut state = scroll_list::State::default();
        let tall = |index| (index as u64, 10_000.0);
        settle_frame(&mut tree, &mut state, count, tall);
        state.scroll_by(5_000.0);
        settle_frame(&mut tree, &mut state, count, tall);
        let (_, _, built) = settle_frame(&mut tree, &mut state, count, |index| (index as u64, 1.0));
        assert!(built <= 101);
        assert_eq!(state.position().0, 1);
        assert_eq!(
            tree.find(Scope::ROOT, 1usize).and_then(|id| tree.area(id)).unwrap().y,
            0.0
        );
    }
}

#[test]
fn queued_movement_and_position_preserve_the_row_offset() {
    for count in [Some(1_000_000), None] {
        let mut tree = Tree::new(Size::new(80.0, 50.0));
        let mut state = scroll_list::State::default();
        state.scroll_by(5_000_000.0);
        settle_frame(&mut tree, &mut state, count, |index| (index as u64, 10.0));
        assert_eq!(state.position().0, 500_000);
        state.scroll_by(1.0);
        state.scroll_by(5.0);
        render_frame(&mut tree, &mut state, count, Input::None, |index| (index as u64, 10.0));
        let (index, offset) = state.position();
        assert_eq!(offset, 5.0);
        state.scroll_to(index + 1, offset);
        let (area, _, _) = render_frame(
            &mut tree,
            &mut state,
            count.map(|count| count + 1),
            Input::None,
            |index| {
                let id = if index == 0 {
                    u32::MAX as u64
                } else {
                    (index - 1) as u64
                };
                (id, 10.0)
            },
        );
        assert_eq!(state.position(), (500_001, 5.0));
        assert_eq!(area.unwrap().y, -5.0);
    }
}

#[test]
fn thumb_end_seeks_the_finite_or_explored_boundary() {
    for id in [None, Some(1)] {
        for (count, extents) in [
            (Some(1), &[1_000.0][..]),
            (Some(3), &[10.0, 10.0, 1_000.0]),
            (Some(20), &[10.0; 20]),
            (Some(3), &[10.0, 500.0, 10.0]),
            (Some(2), &[10.0, 10.0]),
            (None, &[10.0]),
        ] {
            let mut tree = Tree::new(Size::new(80.0, 50.0));
            let mut state = scroll_list::State::default();
            let row = |index: usize| (index as u64, extents[index % extents.len()]);
            settle_frame(&mut tree, &mut state, count, row);
            for phase in [TouchPhase::Down, TouchPhase::Up] {
                render_frame(&mut tree, &mut state, count, pointer(id, phase, 79.5, 49.999), row);
            }
            if tree.next_wake().is_some() {
                settle_frame(&mut tree, &mut state, count, row);
            }
            if let Some(count) = count {
                let area = tree.find(Scope::ROOT, count - 1).and_then(|id| tree.area(id)).unwrap();
                assert_eq!(area.y + area.height, extents.iter().sum::<f32>().min(50.0));
            } else {
                assert_eq!(state.position(), (5, 0.0));
            }
        }
    }
}

#[test]
fn variable_rows_keep_the_thumb_moving_with_the_scroll() {
    let mut tree = Tree::new(Size::new(80.0, 50.0));
    let mut state = scroll_list::State::default();
    let row = |index| (index as u64, [1.0, 1024.0, 16.0, 512.0][index % 4]);
    let mut previous = settle_frame(&mut tree, &mut state, None, row).1.unwrap();
    for delta in [16.0, -16.0] {
        for _ in 0..400 {
            state.scroll_by(delta);
            let thumb = render_frame(&mut tree, &mut state, None, Input::None, row).1.unwrap();
            assert!((thumb.y - previous.y) * delta >= -0.0001);
            if delta > 0.0 {
                assert!(thumb.height <= previous.height);
            }
            assert!(thumb.y >= 0.0 && thumb.y + thumb.height <= 50.00001);
            let idle = render_frame(&mut tree, &mut state, None, Input::None, row).1.unwrap();
            assert_eq!(idle, thumb);
            assert_eq!(tree.next_wake(), None);
            previous = thumb;
        }
    }
    assert_eq!(previous.y, 0.0);
}

#[test]
fn scrolling_up_preserves_the_existing_row_position() {
    for count in [Some(1_000), None] {
        for (before, after) in [(1024.0, 16.0), (16.0, 1024.0)] {
            let mut tree = Tree::new(Size::new(80.0, 50.0));
            let mut state = scroll_list::State::default();
            let row = |index| (index as u64, if index < 20 { before } else { after });
            state.scroll_to(20, 0.0);
            settle_frame(&mut tree, &mut state, count, row);
            let key = 20usize as u64;
            let id = tree.find(Scope::ROOT, key).unwrap();
            let y = tree.area(id).unwrap().y;
            state.scroll_by(-20.0);
            render_frame(&mut tree, &mut state, count, Input::None, row);
            assert_eq!(tree.area(id).unwrap().y, y + 20.0);
            settle_frame(&mut tree, &mut state, count, row);
            assert_eq!(tree.area(id).unwrap().y, y + 20.0);
            state.scroll_by(40.0);
            render_frame(&mut tree, &mut state, count, Input::None, row);
            assert_eq!(tree.area(id).unwrap().y, y - 20.0);
        }
    }
}

#[test]
fn horizontal_rows_flow_along_x() {
    let mut tree = Tree::new(Size::new(50.0, 20.0));
    let mut state = scroll_list::State::default();
    for _ in 0..2 {
        step(&mut tree, Duration::ZERO, Input::None, |ui| {
            let mut list = ScrollList::new(&mut state).axis(Axis::Horizontal).count(10).begin(ui);
            while let Some((index, mut row)) = list.next() {
                row.constrain(Constraints::tight(Size::new(10.0, 20.0)));
                row.layout(()).child().key(Scope::ROOT, index).insert(());
            }
        });
    }
    assert_eq!(
        tree.find(Scope::ROOT, 2usize).and_then(|id| tree.area(id)),
        Some(Rect::new(20.0, 0.0, 10.0, 20.0))
    );
}

#[test]
fn animated_requests_settle_nearby_and_far() {
    let mut tree = Tree::new(Size::new(80.0, 50.0));
    let mut state = scroll_list::State::default();
    let animation = Tween::new(0.250, Easing::LINEAR);
    let mut frame = |state: &mut scroll_list::State<f32>, millis| {
        step(&mut tree, Duration::from_millis(millis), Input::None, |ui| {
            let mut list = ScrollList::new(state).count(1_000).animation(animation).begin(ui);
            while let Some((_, mut row)) = list.next() {
                row.constrain(Constraints::tight(Size::new(80.0, 10.0))).insert(());
            }
        });
    };
    frame(&mut state, 0);
    frame(&mut state, 0);

    // animated scroll_by
    state.scroll_by(100.0);
    frame(&mut state, 0);
    frame(&mut state, 125);
    assert_eq!(state.position(), (5, 0.0));
    assert!(state.is_moving());
    frame(&mut state, 250);
    assert_eq!(state.position(), (10, 0.0));
    assert!(!state.is_moving());

    // nearby animated scroll_to (inside sample window)
    state.scroll_to(12, 4.0);
    frame(&mut state, 250);
    frame(&mut state, 375);
    assert_eq!(state.position(), (11, 2.0));
    frame(&mut state, 500);
    assert_eq!(state.position(), (12, 4.0));
    assert!(!state.is_moving());

    // far animated scroll_to (outside sample window)
    state.scroll_to(500, 3.0);
    frame(&mut state, 500);
    frame(&mut state, 625);
    assert!(state.position().0 > 100 && state.position().0 < 500);
    assert!(state.is_moving());
    frame(&mut state, 750);
    assert_eq!(state.position(), (500, 3.0));
    assert!(!state.is_moving());

    // jump_to skips animation
    state.jump_to(0, 0.0);
    frame(&mut state, 750);
    assert_eq!(state.position(), (0, 0.0));
    assert!(!state.is_moving());
}

#[test]
fn stopping_inertia_does_not_click_row() {
    let mut tree = Tree::new(Size::new(80.0, 50.0));
    tree.set_slop(Slop::new().touch(6.0).mouse(2.0));
    let mut state = scroll_list::State::default();
    let mut time = Duration::ZERO;
    // whether a row or the parent was clicked, a parent horizontal drag started, the list is moving, its position and the thumb area
    let mut frame = |input| {
        time += Duration::from_millis(16);
        let (mut clicked, mut swiped, mut thumb) = (false, false, None);
        step(&mut tree, time, input, |mut ui| {
            swiped = ui.interact(interact::drag().axis(Axis::Horizontal)).active;
            clicked = ui.interact(interact::press()).clicked;
            let mut list = ScrollList::new(&mut state)
                .count(100)
                .begin(ui.layout(()).into_child().ui());
            while let Some((_, mut row)) = list.next() {
                row.constrain(Constraints::tight(Size::new(79.0, 20.0)));
                clicked |= row.interact(interact::press()).clicked;
                row.insert(());
            }
            if let Some(mut bar) = list.scrollbar() {
                bar.track.fit(Fit::exact(Size::uniform(1.0)));
                thumb = Some(bar.thumb().id());
            }
        });
        let thumb: Option<Rect<f32>> = thumb.and_then(|id| tree.area(id));
        (clicked, swiped, state.is_moving(), state.position(), thumb)
    };
    frame(Input::None);
    frame(Input::None);
    for touch in [1, 3, 5] {
        frame(pointer(Some(touch), TouchPhase::Down, 40.0, 40.0));
        frame(pointer(Some(touch), TouchPhase::Move, 40.0, 10.0));
        assert!(!frame(pointer(Some(touch), TouchPhase::Up, 40.0, 10.0)).0);
        let (_, _, moving, coasting, thumb) = frame(Input::None);
        assert!(moving);
        if touch == 1 {
            // a tap stops the list without reaching the row under it
            assert!(!frame(pointer(Some(2), TouchPhase::Down, 40.0, 25.0)).2);
            assert!(!frame(pointer(Some(2), TouchPhase::Up, 40.0, 25.0)).0);
        } else if touch == 3 {
            // catching a coasting list resumes scrolling immediately without waiting for slop
            assert!(!frame(pointer(Some(4), TouchPhase::Down, 20.0, 25.0)).2);
            let (_, swiped, _, dragged, _) = frame(pointer(Some(4), TouchPhase::Move, 20.0, 23.0));
            assert!(!swiped && dragged > coasting);
            assert!(!frame(pointer(Some(4), TouchPhase::Up, 20.0, 23.0)).0);
        } else {
            // the thumb is still grabbed, moving the list with it rather than against it
            let thumb = thumb.unwrap();
            let y = thumb.y + thumb.height / 2.0;
            frame(pointer(Some(6), TouchPhase::Down, 79.5, y));
            let (_, _, moving, dragged, _) = frame(pointer(Some(6), TouchPhase::Move, 79.5, y + 5.0));
            assert!(!moving && dragged.0 > coasting.0 + 5);
        }
    }
}

#[test]
fn unmeasured_viewport_discards_frame() {
    let mut tree = Tree::new(Size::new(200.0, 100.0));
    let mut state = scroll_list::State::default();
    let mut build = |mounted: bool| {
        let mut list_id = None;
        let mut passes = 0;
        step(&mut tree, Duration::ZERO, Input::None, |ui| {
            passes += 1;
            let mut row = ui.layout(flex::row());
            row.child().ui().fit(Fit::exact(Size::new(60.0, 100.0)));
            if mounted {
                let slot = row.child().item(flex::item().grow()).ui();
                list_id = Some(slot.id());
                let mut list = ScrollList::new(&mut state).count(20).begin(slot);
                while let Some((_, mut item)) = list.next() {
                    item.fit(Fit::exact(Size::new(140.0, 20.0)));
                }
            }
        });
        (passes, list_id.and_then(|id| tree.area(id)))
    };
    let (passes, area) = build(true);
    assert_eq!(passes, 2);
    assert_eq!(area.unwrap().width, 140.0);
    let (passes, area) = build(true);
    assert_eq!(passes, 1);
    assert_eq!(area.unwrap().width, 140.0);
    assert_eq!(build(false).0, 1);
    let (passes, area) = build(true);
    assert_eq!(passes, 2);
    assert_eq!(area.unwrap().width, 140.0);
    let (passes, area) = build(true);
    assert_eq!(passes, 1);
    assert_eq!(area.unwrap().width, 140.0);
}

fn settle_frame(
    tree: &mut Tree<()>,
    state: &mut scroll_list::State<f32>,
    count: Option<usize>,
    row: impl Fn(usize) -> (u64, f32),
) -> (Option<Rect<f32>>, Option<Rect<f32>>, usize) {
    for _ in 0..8 {
        let result = render_frame(tree, state, count, Input::None, &row);
        if tree.next_wake().is_none() {
            return result;
        }
    }
    panic!("virtual list did not converge");
}

fn render_frame(
    tree: &mut Tree<()>,
    state: &mut scroll_list::State<f32>,
    count: Option<usize>,
    input: Input<f32>,
    row: impl Fn(usize) -> (u64, f32),
) -> (Option<Rect<f32>>, Option<Rect<f32>>, usize) {
    let mut thumb = None;
    let mut built = 0;
    step(tree, Duration::ZERO, input, |ui| {
        let mut list = ScrollList::new(&mut *state)
            .count(count)
            .begin(ui)
            .keys(|index| row(index).0);
        while let Some((index, mut ui)) = list.next() {
            built += 1;
            let (id, extent) = row(index);
            // a marker in the root scope covers the row so the tree can find it
            ui.constrain(Constraints::tight(Size::new(79.0, extent)));
            ui.layout(()).child().key(Scope::ROOT, id).insert(());
        }
        if let Some(mut bar) = list.scrollbar() {
            bar.track.fit(Fit::exact(Size::uniform(1.0)));
            thumb = Some(bar.thumb().id());
        }
    });
    (
        tree.find(Scope::ROOT, row(state.position().0).0)
            .and_then(|id| tree.area(id)),
        thumb.and_then(|id| tree.area(id)),
        built,
    )
}
