use std::{cell::Cell, time::Duration};

use blit::{
    Animation, Fit, Point, Scope, Size, Slop, Spring, Tree,
    input::{Input, Modifiers, ScrollPhase, TouchPhase},
};
use blit_widget::{Scroll, interact, layout::flex, scroll};

use super::{new_tree, step};

#[test]
fn release_preserves_recent_velocity() {
    for gap in [0, 16, 33, 100, 500] {
        let mut tree = Tree::new(Size::uniform(200.0));
        let mut state = scroll::State::new();
        let mut frame = |millis, input| {
            step(&mut tree, Duration::from_millis(millis), input, |ui| {
                let scroll = Scroll::new(&mut state).begin(ui);
                scroll.content().fit(Fit::exact(Size::new(200.0, 4000.0)));
            });
        };
        let wheel = |phase, y| Input::Scroll {
            position: Point::new(50.0, 50.0),
            delta: Point::new(0.0, y),
            continuous: true,
            phase,
            modifiers: Modifiers::NONE,
        };
        frame(0, Input::None);
        frame(16, Input::None);
        frame(32, wheel(ScrollPhase::Started, 0.0));
        frame(48, wheel(ScrollPhase::Moved, 16.0));
        frame(64, wheel(ScrollPhase::Moved, 16.0));
        frame(64 + gap, wheel(ScrollPhase::Ended, 0.0));
        assert_eq!(state.is_moving(), gap < 100);
    }
}

#[test]
fn touch_motion_stops_and_survives_batched_release() {
    for held in [false, true] {
        let mut tree = Tree::new(Size::uniform(200.0));
        tree.set_slop(Slop::new().touch(6.0).mouse(2.0));
        let mut state = scroll::State::<f32>::new();
        let mut frame = |millis, phase: Option<TouchPhase>, y| {
            let input = phase.map_or(Input::None, |phase| Input::Touch {
                id: 1,
                position: Point::new(50.0, y),
                phase,
            });
            step(&mut tree, Duration::from_millis(millis), input, |ui| {
                let mut scroll = Scroll::new(&mut state).begin(ui);
                if let Some(bar) = scroll.scrollbar() {
                    bar.thumb();
                }
                scroll.content().fit(Fit::exact(Size::new(200.0, 4000.0)));
            });
            (state.offset, state.is_moving())
        };
        frame(0, None, 0.0);
        frame(16, None, 0.0);
        frame(32, Some(TouchPhase::Down), 180.0);
        let (offset, _) = frame(48, Some(TouchPhase::Move), 150.0);
        assert!((offset - 24.0).abs() < 0.001);
        if held {
            assert!(!frame(500, Some(TouchPhase::Up), 150.0).1);
            assert_eq!(frame(516, None, 0.0).0, offset);
        } else {
            assert!(frame(48, Some(TouchPhase::Up), 130.0).1);
            let (coasting, _) = frame(64, None, 0.0);
            assert!(coasting > offset + 20.0);
            assert_eq!(frame(80, Some(TouchPhase::Down), 100.0), (coasting, false));
            assert_eq!(frame(96, None, 0.0), (coasting, false));
        }
    }
}

#[test]
fn scrollbars_appear_on_overflow_and_floating_ones_leave_the_content_width() {
    for (floating, height, width) in [(false, 400.0, 199.0), (true, 400.0, 200.0), (false, 100.0, 200.0)] {
        let mut tree = new_tree();
        let mut state = scroll::State::<f32>::new();
        let mut frame = || {
            step(&mut tree, Duration::ZERO, Input::None, |ui| {
                let mut scroll = Scroll::new(&mut state).floating(floating).begin(ui);
                let bar = scroll.scrollbar().map(|mut bar| {
                    bar.track.fit(Fit::exact(Size::uniform(1.0)));
                    (bar.track.area(), bar.thumb().area())
                });
                let mut ui = scroll.content();
                ui.fit(Fit::exact(Size::new(0.0, height)));
                (ui.area(), bar)
            })
        };
        // the bar appears once a layout shows overflow and has an area the build after
        frame();
        frame();
        let (area, bar) = frame();
        assert_eq!(area.unwrap().width, width);
        assert_eq!(bar.is_some(), height > 200.0);
        if let Some((track, thumb)) = bar {
            let (track, thumb) = (track.unwrap(), thumb.unwrap());
            assert!(track.y < 200.0 && track.height > 0.0 && thumb.height > 0.0);
        }
    }
}

#[test]
fn requests_and_focus_reveal_content() {
    let mut tree = new_tree();
    let mut state = scroll::State::<f32>::new();
    let focused = Cell::new(None);
    let target = Cell::new(None);
    let mut frame = |state: &mut scroll::State<f32>| {
        for _ in 0..3 {
            step(&mut tree, Duration::ZERO, Input::None, |ui| {
                let mut scroll = Scroll::new(state).begin(ui);
                if let Some(bar) = scroll.scrollbar() {
                    bar.thumb();
                }
                let mut rows = scroll.content().layout(flex::column());
                for index in 10..20u8 {
                    let mut row = rows.child().key(Scope::ROOT, index).ui();
                    if index == 17 {
                        target.set(Some(row.id()));
                    }
                    row.interact(interact::focus());
                    if focused.get() == Some(index) {
                        row.focus();
                    }
                    row.fit(Fit::exact(Size::new(200.0, 100.0)));
                }
            });
        }
        state.offset
    };
    frame(&mut state);
    state.reveal(target.get().unwrap());
    assert_eq!(frame(&mut state), 600.0);
    assert!(!state.is_moving());
    // a focus change reveals once, so scrolling away from a row that stays focused sticks
    state.scroll_to(0.0);
    frame(&mut state);
    focused.set(Some(17));
    assert_eq!(frame(&mut state), 600.0);
    state.scroll_to(0.0);
    assert_eq!(frame(&mut state), 0.0);
}

#[test]
fn animated_requests_retarget_bound_and_settle() {
    let mut tree = Tree::new(Size::uniform(100.0));
    let mut state = scroll::State::new();
    let spring = Spring::new(0.500, 0.3).rest_distance(0.01).rest_speed(0.01);
    let mut frame = |state: &mut scroll::State<f32>, animation: Animation, millis| {
        step(&mut tree, Duration::from_millis(millis), Input::None, |ui| {
            let scroll = Scroll::new(state).animation(animation).begin(ui);
            scroll.content().fit(Fit::exact(Size::new(100.0, 1000.0)));
        });
    };
    frame(&mut state, Animation::default(), 0);
    frame(&mut state, Animation::default(), 0);
    state.scroll_to(500.0);
    frame(&mut state, spring.into(), 0);
    frame(&mut state, spring.into(), 30);
    let moving = state.offset;
    assert!(moving > 0.0 && moving < 500.0);
    state.scroll_to(0.0);
    frame(&mut state, spring.into(), 30);
    assert_eq!(state.offset, moving);
    frame(&mut state, spring.into(), 31);
    assert!(state.offset > moving);
    state.scroll_to(10_000.0);
    frame(&mut state, spring.into(), 31);
    frame(&mut state, spring.into(), 2000);
    frame(&mut state, spring.into(), 2000);
    assert_eq!(state.offset, 900.0);
    assert!(!state.is_moving());
    state.scroll_to(300.0);
    frame(&mut state, Animation::default(), 2000);
    assert_eq!(state.offset, 300.0);
    assert_eq!(tree.next_wake(), None);
}
