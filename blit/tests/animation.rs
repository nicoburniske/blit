use blit::internal::animator::Animator;

use super::*;

#[test]
fn motions() {
    let motion = 1000;
    for named in [false, true] {
        let (mut tree, mut context) = tree(Size::new(1.0, 5.0));
        for (extent, gap, millis, area, sibling, pending) in [
            (1.0, 0.0, 0, Rect::new(0.0, 0.0, 1.0, 1.0), 1.0, false),
            (3.0, 2.0, 0, Rect::new(0.0, 0.0, 1.0, 1.0), 3.0, true),
            (3.0, 2.0, 500, Rect::new(0.0, 1.0, 1.0, 2.0), 4.0, true),
            (3.0, 2.0, 1000, Rect::new(0.0, 2.0, 1.0, 3.0), 5.0, false),
        ] {
            let build = |ui: Ui<'_>| {
                let mut column = ui.layout(Column);
                let child = if named {
                    column.child().key(Scope::ROOT, motion)
                } else {
                    column.child()
                };
                let mut child = child.item(gap).ui();
                child.motion(Motion::new(Tween::new(1.0, Easing::LINEAR)).height().y());
                let node = child.id();
                child.layout(()).child().insert(Fill('X', Size::new(1.0, extent)));
                let measured = column.layout_child(node, Constraints::new().width(1.0));
                assert_eq!(measured, area.size());
                column.child().insert(Fill('Y', Size::uniform(1.0)));
            };
            let time = Duration::from_millis(millis);
            render_inputs(&mut tree, &mut context, time, [], build);
            assert_eq!(
                context.commands,
                [Paint('X', area), Paint('Y', Rect::new(0.0, sibling, 1.0, 1.0))]
            );
            // the frame after settles without changing the motion
            render_inputs(&mut tree, &mut context, time, [], build);
            assert_eq!(tree.next_wake(), pending.then_some(time));
        }
    }
}

#[test]
fn animation_and_timers() {
    let (mut tree, mut context) = tree(Size::uniform(1.0));
    for (target, millis, expected, fired) in [(0.0, 0, 0.0, false), (1.0, 0, 0.0, false), (1.0, 500, 0.5, true)] {
        let result = render_inputs(
            &mut tree,
            &mut context,
            Duration::from_millis(millis),
            [],
            |ui: Ui<'_>| {
                (
                    ui.animate(target, Tween::new(1.0, Easing::LINEAR)).value(),
                    ui.timer(Duration::from_millis(500)).fired(),
                )
            },
        );
        assert_eq!(result, (expected, fired));
    }
    assert_eq!(tree.next_wake(), Some(Duration::from_millis(500)));
}

#[test]
fn initial_value_and_timer_phase() {
    let (mut tree, mut context) = tree(Size::uniform(1.0));
    // the last build settles with nothing left to wake for
    for (millis, value, phase, wake) in [
        (0, 10.0, 0.0, Some(0)),
        (500, 5.0, 0.5, Some(500)),
        (1000, 0.0, 1.0, Some(1000)),
        (1000, 0.0, 1.0, None),
    ] {
        let time = Duration::from_millis(millis);
        let result = render_inputs(&mut tree, &mut context, time, [], |ui: Ui<'_>| {
            (
                ui.animate(0.0, Tween::new(1.0, Easing::LINEAR)).initial(10.0).value(),
                ui.timer(Duration::from_secs(1)).phase(Duration::ZERO),
            )
        });
        assert_eq!(result, (value, phase), "{millis}ms");
        assert_eq!(tree.next_wake(), wake.map(Duration::from_millis), "{millis}ms");
    }
}

#[test]
fn repeated_calls_from_one_site_are_keyed_by_order() {
    let (mut tree, mut context) = tree(Size::uniform(1.0));
    let tween = Tween::new(1.0, Easing::LINEAR);
    let mut next = |millis, targets: [f32; 2]| {
        render_inputs(
            &mut tree,
            &mut context,
            Duration::from_millis(millis),
            [],
            |ui: Ui<'_>| targets.map(|target| (ui.animate(target, tween).value(), ui.timer(Duration::ZERO).fired())),
        )
    };
    assert_eq!(next(0, [0.0, 10.0]), [(0.0, true), (10.0, true)]);
    // only the first retargets
    assert_eq!(next(500, [100.0, 10.0]), [(0.0, false), (10.0, false)]);
    assert_eq!(next(1000, [100.0, 10.0]), [(50.0, false), (10.0, false)]);
}

#[test]
fn phase_wakes_until_paused() {
    let (mut tree, mut context) = tree(Size::uniform(10.0));
    let period = Duration::from_secs(1);

    #[derive(Clone, Copy)]
    enum Action {
        None,
        Pause,
        Resume,
        Reset,
    }

    for (millis, action, interval, expected, cycles, paused, wake) in [
        (0, Action::None, 0, 0.0, 0, false, Some(0)),
        (250, Action::Pause, 0, 0.25, 0, true, None),
        (750, Action::None, 0, 0.25, 0, true, None),
        (750, Action::Reset, 0, 0.0, 0, true, None),
        (1000, Action::None, 0, 0.0, 0, true, None),
        (1000, Action::Resume, 0, 0.0, 0, false, Some(1000)),
        (1250, Action::None, 200, 0.25, 0, false, Some(1450)),
        (1900, Action::None, 200, 0.9, 0, false, Some(2000)),
        (2500, Action::Pause, 0, 0.5, 1, true, None),
        (3000, Action::Resume, 0, 0.5, 1, false, Some(3000)),
        (3750, Action::None, 0, 0.25, 2, false, Some(3750)),
        (4000, Action::Reset, 0, 0.0, 0, false, Some(4000)),
        (4250, Action::None, 0, 0.25, 0, false, Some(4250)),
    ] {
        for step in [action, Action::None] {
            let (value, count, is_paused) = render_inputs(
                &mut tree,
                &mut context,
                Duration::from_millis(millis),
                [],
                |ui: Ui<'_>| {
                    let mut anim = ui.interval(period);
                    let mut root = ui.layout(());
                    root.child().insert(());
                    match step {
                        Action::None => {}
                        Action::Pause => anim.set_paused(true),
                        Action::Resume => anim.set_paused(false),
                        Action::Reset => anim.reset(),
                    }
                    (anim.phase(Duration::from_millis(interval)), anim.count(), anim.paused())
                },
            );
            assert_eq!((value, count, is_paused), (expected, cycles, paused), "{millis}ms");
        }
        assert_eq!(tree.next_wake(), wake.map(Duration::from_millis), "{millis}ms");
    }
}

#[test]
fn tween_retargeting() {
    for restart in [false, true] {
        let mut animator = Animator::new([0.0], Animation::default());
        animator.advance(
            [100.0],
            [true],
            Tween::new(1.0, Easing::EASE_IN_QUAD),
            Duration::ZERO,
            true,
        );
        let animation = Tween::new(2.0, Easing::LINEAR).restart(restart);
        for (millis, expected) in [
            (500, [25.0, 25.0]),
            (750, [56.015625, 36.875]),
            (1000, [76.875, 48.75]),
            (2500, [120.0, 120.0]),
        ] {
            assert_eq!(
                animator
                    .advance([120.0], [true], animation, Duration::from_millis(millis), true)
                    .0,
                [expected[usize::from(restart)]],
            );
        }
        assert!(!animator.is_active());
    }

    let mut animator = Animator::new([0.0], Animation::default());
    let linear = Tween::new(1.0, Easing::LINEAR);
    animator.advance([100.0], [true], linear, Duration::ZERO, true);
    animator.advance([120.0], [true], linear, Duration::from_millis(500), true);
    let mut restarted = animator.clone();
    animator.advance([-20.0], [true], linear, Duration::from_millis(750), true);
    let value = animator
        .advance([-20.0], [true], linear, Duration::from_millis(1000), true)
        .0[0];
    assert!((value - 68.65234).abs() < 0.0001);
    let restart = linear.restart(true);
    restarted.advance([-20.0], [true], restart, Duration::from_millis(750), true);
    assert_eq!(
        restarted
            .advance([-20.0], [true], restart, Duration::from_millis(1000), true)
            .0,
        [56.171875]
    );
    assert_eq!(
        animator
            .advance([-20.0], [true], Animation::default(), Duration::from_millis(1100), true)
            .0,
        [-20.0]
    );
    assert!(!animator.is_active());
}

#[test]
fn tween_retargeting_carries_velocity() {
    let mut animator = Animator::new([0.0], Animation::default());
    let animation = Tween::new(1.0, Easing::EASE_IN_QUAD);
    let mut previous = 0.0;
    for (millis, target) in [(0, 100.0), (200, 200.0), (300, -100.0), (400, 300.0), (500, -200.0)] {
        let now = Duration::from_millis(millis);
        let next = now + Duration::from_micros(100);
        let mut unchanged = animator.clone();
        let position = unchanged.advance([previous], [true], animation, now, true).0;
        let continuing = unchanged.advance([previous], [true], animation, next, true).0[0];
        assert_eq!(animator.advance([target], [true], animation, now, false).0, position);
        assert_eq!(animator.advance([target], [true], animation, now, true).0, position);
        let value = animator.advance([target], [true], animation, next, true).0[0];
        assert!((value - continuing).abs() < 0.001);
        previous = target;
    }
    assert_eq!(
        animator.advance([previous], [true], animation, Duration::from_secs(2), true),
        ([previous], [false])
    );
}

#[test]
fn delay_holds_before_moving() {
    let linear = Tween::new(1.0, Easing::LINEAR).delay(0.500);
    let spring = Spring::new(1.0, 0.0).delay(0.500);
    for animation in [Animation::from(linear), Animation::from(spring)] {
        let mut animator = Animator::new([0.0], Animation::default());
        for millis in [0, 250, 500] {
            assert_eq!(
                animator.advance([100.0], [true], animation, Duration::from_millis(millis), true),
                ([0.0], [true])
            );
        }
        let value = animator
            .advance([100.0], [true], animation, Duration::from_millis(750), true)
            .0[0];
        assert!(value > 0.0 && value < 100.0);
        assert_eq!(
            animator.advance([100.0], [true], animation, Duration::from_secs(10), true),
            ([100.0], [false])
        );

        // reverting during the hold never moves
        let mut animator = Animator::new([0.0], Animation::default());
        animator.advance([100.0], [true], animation, Duration::ZERO, true);
        for millis in [250, 750, 1000, 1500] {
            assert_eq!(
                animator
                    .advance([0.0], [true], animation, Duration::from_millis(millis), true)
                    .0,
                [0.0]
            );
        }
        assert!(!animator.is_active());

        // a displaced curve at rest holds too
        let mut displaced = Animator::new([0.0], animation);
        displaced.displace(0, 50.0, Duration::ZERO);
        assert_eq!(
            displaced.advance([0.0], [true], animation, Duration::from_millis(250), true),
            ([50.0], [true])
        );

        // an explicit velocity ends the hold
        animator.advance([100.0], [true], animation, Duration::from_secs(2), true);
        animator.set_velocity(0, 0.0, Duration::from_secs(2));
        let later = Duration::from_millis(2250);
        assert!(animator.advance([100.0], [true], animation, later, true).0[0] > 0.0);
    }

    // a changed delay or restart alone leaves a running curve alone
    let plain = Tween::new(1.0, Easing::LINEAR);
    let mut animator = Animator::new([0.0], Animation::default());
    animator.advance([100.0], [true], plain, Duration::ZERO, true);
    let changed = plain.delay(0.250).restart(true);
    let half = Duration::from_millis(500);
    assert_eq!(animator.advance([100.0], [true], changed, half, true).0, [50.0]);
    assert_eq!(
        animator.advance([100.0], [true], changed, Duration::from_secs(1), true),
        ([100.0], [false])
    );
}

#[test]
fn delayed_animation_sleeps_until_it_launches() {
    let (mut tree, mut context) = tree(Size::uniform(1.0));
    let tween = Tween::new(1.0, Easing::LINEAR).delay(2.0);
    for (target, millis, wake) in [(0.0, 0, 0), (1.0, 0, 2000), (1.0, 2000, 2000), (1.0, 2500, 2500)] {
        let time = Duration::from_millis(millis);
        // every other build settles, leaving only the animation to wake for
        for _ in 0..2 {
            render_inputs(&mut tree, &mut context, time, [], |ui: Ui<'_>| {
                ui.animate(target, tween).value()
            });
        }
        if target != 0.0 {
            assert_eq!(tree.next_wake(), Some(Duration::from_millis(wake)), "{millis}ms");
        }
    }
}

#[test]
fn retargeted_motion_measurement() {
    let (mut tree, mut context) = tree(Size::uniform(100.0));
    for (extent, millis, expected) in [
        (1.0, 0, 1.0),
        (3.0, 0, 1.0),
        (5.0, 500, 2.0),
        (5.0, 750, 3.03125),
        (5.0, 1000, 3.75),
        (5.0, 1500, 5.0),
        (5.0, 1500, 5.0),
    ] {
        let node = render_inputs(
            &mut tree,
            &mut context,
            Duration::from_millis(millis),
            [],
            |ui: Ui<'_>| {
                let mut column = ui.layout(Column);
                let mut child = column.child().ui();
                child.motion(Motion::new(Tween::new(1.0, Easing::LINEAR)).height());
                let node = child.id();
                child.insert(Fill('X', Size::new(1.0, extent)));
                drop(child);
                let size = column.layout_child(node, Constraints::loose(Size::uniform(100.0)));
                assert_eq!(size.height, expected);
                column.child().insert(Fill('Y', Size::uniform(1.0)));
                node
            },
        );
        assert_eq!(tree.area(node).unwrap().height, expected);
        assert_eq!(
            context.commands.last(),
            Some(&Paint('Y', Rect::new(0.0, expected, 1.0, 1.0)))
        );
    }
    assert_eq!(tree.next_wake(), None);
}

#[test]
fn spring_retargeting_and_velocity() {
    let spring = Spring::new(0.500, 0.3);
    let mut animator = Animator::new([0.0], Animation::default());
    animator.advance([1.0], [true], spring, Duration::ZERO, true);
    let time = Duration::from_millis(30);
    let position = animator.advance([1.0], [true], spring, time, true).0[0];
    let mut restarted = animator.clone();
    assert_eq!(animator.advance([-1.0], [true], spring, time, true).0, [position]);
    let restart = spring.restart(true);
    assert_eq!(restarted.advance([-1.0], [true], restart, time, true).0, [position]);
    assert!(
        animator
            .advance([-1.0], [true], spring, time + Duration::from_millis(1), true)
            .0[0]
            > position
    );
    assert!(
        restarted
            .advance([-1.0], [true], restart, time + Duration::from_millis(1), true)
            .0[0]
            < position
    );
    assert_eq!(
        animator
            .advance([-1.0], [true], spring, Duration::from_secs(10), true)
            .0,
        [-1.0]
    );
    assert!(!animator.is_active());

    let mut launched = Animator::new([0.0], Animation::default());
    launched.advance([1.0], [true], spring, Duration::ZERO, true);
    launched.set_velocity(0, -10.0, Duration::ZERO);
    assert!(
        launched
            .advance([1.0], [true], spring, Duration::from_millis(1), true)
            .0[0]
            < 0.0
    );

    let mut at_target = Animator::new([0.0], Animation::default());
    at_target.advance([0.0], [true], spring, Duration::ZERO, true);
    at_target.set_velocity(0, 5.0, Duration::ZERO);
    assert!(
        at_target
            .advance([0.0], [true], spring, Duration::from_millis(10), true)
            .0[0]
            > 0.0
    );
    assert_eq!(
        at_target
            .advance([0.0], [true], spring, Duration::from_secs(10), true)
            .0,
        [0.0]
    );
    at_target.advance([0.0], [true], spring, Duration::from_secs(11), true);
    assert!(!at_target.is_active());

    let mut tween = Animator::new([0.0], Animation::default());
    let linear = Tween::new(1.0, Easing::LINEAR);
    tween.advance([1.0], [true], linear, Duration::ZERO, true);
    assert_eq!(
        tween.advance([0.5], [true], spring, Duration::from_millis(500), true).0,
        [0.5]
    );
    assert!(tween.advance([0.5], [true], spring, Duration::from_millis(501), true).0[0] > 0.5);
}

#[test]
fn spring_to_tween_carries_velocity() {
    let spring = Spring::new(0.500, 0.3);
    for easing in [Easing::LINEAR, Easing::EASE_IN_QUAD, Easing::EASE_OUT_QUAD] {
        for restart in [false, true] {
            let mut animator = Animator::new([0.0], Animation::default());
            animator.advance([1.0], [true], spring, Duration::ZERO, true);
            let now = Duration::from_millis(30);
            let next = now + Duration::from_micros(100);
            let position = animator.advance([1.0], [true], spring, now, false).0[0];
            let continuing = animator.advance([1.0], [true], spring, next, false).0[0];
            let tween = Tween::new(1.0, easing).restart(restart);
            assert_eq!(animator.advance([-1.0], [true], tween, now, false).0, [position]);
            assert_eq!(animator.advance([-1.0], [true], tween, now, true).0, [position]);
            let value = animator.advance([-1.0], [true], tween, next, true).0[0];
            let speed = (value - position) / 0.0001;
            let expected = (-1.0 - position) * easing.value(0.0001) / 0.0001
                + if restart { 0.0 } else { (continuing - position) / 0.0001 };
            assert!(
                (speed - expected).abs() < 0.02,
                "{easing:?}, {restart}: {speed} != {expected}"
            );
            assert_eq!(
                animator.advance([-1.0], [true], tween, Duration::from_secs(2), true),
                ([-1.0], [false]),
            );
        }
    }
}

#[test]
fn set_velocity_overrides_carried_velocity() {
    for animation in [
        Animation::Spring(Spring::new(0.500, 0.3)),
        Tween::new(1.0, Easing::LINEAR).into(),
        Tween::new(1.0, Easing::EASE_IN_QUAD).into(),
        Tween::new(1.0, Easing::EASE_OUT_QUAD).into(),
    ] {
        for velocity in [-2.0, 0.0, 2.0] {
            let mut animator = Animator::new([0.0], Animation::default());
            let mut now = Duration::ZERO;
            for target in [0.0, 1.0, -1.0] {
                let position = animator.values;
                let expected = match animation {
                    Animation::Spring(_) => velocity,
                    Animation::Tween(tween) => {
                        velocity + (target - position[0]) * tween.easing.value(0.0001) / 0.0001 / tween.duration
                    }
                };
                assert_eq!(animator.advance([target], [true], animation, now, true).0, position);
                animator.set_velocity(0, velocity, now);
                // nothing to do at rest without a velocity
                assert_eq!(animator.is_active(), velocity != 0.0 || target != 0.0);
                now += Duration::from_micros(100);
                let value = animator.advance([target], [true], animation, now, true).0[0];
                let speed = (value - position[0]) / 0.0001;
                assert!((speed - expected).abs() < 0.02, "{animation:?}: {speed} != {expected}");
            }
            assert_eq!(
                animator.advance([-1.0], [true], animation, Duration::from_secs(10), true),
                ([-1.0], [false]),
            );
        }
    }
}

#[test]
fn spring_timestep_and_bounce() {
    for bounce in [1.0, 0.5, 0.000001, 0.0, -0.000001, -0.5, -0.999] {
        let spring = Spring::new(0.500, bounce);
        let mut direct = Animator::new([0.0], Animation::default());
        direct.advance([10.0], [true], spring, Duration::ZERO, true);
        direct.set_velocity(0, 3.0, Duration::ZERO);
        let mut divided = direct.clone();
        let expected = direct
            .advance([10.0], [true], spring, Duration::from_millis(100), true)
            .0[0];
        let mut actual = 0.0;
        for millis in 1..=100 {
            actual = divided
                .advance([10.0], [true], spring, Duration::from_millis(millis), true)
                .0[0];
        }
        assert!((actual - expected).abs() < 0.0001, "{bounce}: {actual} != {expected}");
        assert!(
            direct
                .advance([10.0], [true], spring, Duration::from_secs(100_000), true)
                .0[0]
                .is_finite()
        );
        if bounce < 1.0 {
            assert!(!direct.is_active());
        }
    }
    let mut animator = Animator::new([0.0], Animation::default());
    let instant = Spring::new(0.0, 0.3);
    assert_eq!(
        animator.advance([10.0], [true], instant, Duration::ZERO, true),
        ([10.0], [false])
    );
    animator.set_velocity(0, 5.0, Duration::ZERO);
    assert!(!animator.is_active());
}

#[test]
fn integer_springs_preserve_fractional_motion() {
    let spring = Animation::Spring(Spring::new(0.500, 0.0));
    let base = 2_000_000_000;
    let mut cells = Animator::new([base], Animation::default());
    let mut pixels = Animator::new([0.0], Animation::default());
    cells.advance([base + 8], [true], spring, Duration::ZERO, true);
    pixels.advance([8.0], [true], spring, Duration::ZERO, true);
    let mut cell = base;
    for millis in 1..=2000 {
        let time = Duration::from_millis(millis);
        cell = cells.advance([base + 8], [true], spring, time, true).0[0];
        let pixel = pixels.advance([8.0], [true], spring, time, true).0[0];
        assert!(((cell - base) as f32 - pixel).abs() <= 0.50001);
    }
    assert_eq!(cell, base + 8);
    assert!(!cells.is_active());
}

#[test]
fn spring_motion_measurement_and_settling() {
    let (mut tree, mut context) = tree(Size::uniform(100.0));
    let id = 1101;
    let spring = Spring::new(0.500, 0.0);
    for (extent, millis) in [(1.0, 0), (3.0, 0), (3.0, 100), (3.0, 10_000)] {
        let time = Duration::from_millis(millis);
        let (node, measured) = render_inputs(&mut tree, &mut context, time, [], |ui: Ui<'_>| {
            let mut column = ui.layout(Column);
            let mut child = column.child().key(Scope::ROOT, id).ui();
            child.motion(Motion::new(spring).height());
            let node = child.id();
            child.insert(Fill('X', Size::new(1.0, extent)));
            drop(child);
            (
                node,
                column.layout_child(node, Constraints::loose(Size::uniform(100.0))),
            )
        });
        let expected = if millis == 0 {
            1.0
        } else if millis == 100 {
            let omega_t = std::f32::consts::TAU * 2.0 * 0.1;
            3.0 - 2.0 * (1.0 + omega_t) * (-omega_t).exp()
        } else {
            3.0
        };
        assert!((measured.height - expected).abs() < 0.00001);
        assert_eq!(tree.area(node).unwrap().height, measured.height);
    }
    render_inputs(&mut tree, &mut context, Duration::from_secs(10), [], |ui: Ui<'_>| {
        ui.layout(Column)
            .child()
            .key(Scope::ROOT, id)
            .ui()
            .motion(Motion::new(spring).height())
            .insert(Fill('X', Size::new(1.0, 3.0)));
    });
    assert_eq!(tree.next_wake(), None);
}

#[test]
fn easing_curves() {
    for [x1, y1, x2, y2] in [
        [0.8, -0.5, 0.2, 1.5],
        [0.0, 1.0, 0.0, 1.0],
        [1.0, 0.0, 1.0, 0.0],
        [1.0 / 3.0, -0.5, 2.0 / 3.0, 1.5],
    ] {
        let easing = Easing([x1, y1, x2, y2]);
        assert_eq!(easing.value(0.0), 0.0);
        assert_eq!(easing.value(1.0), 1.0);
        for i in 1..100 {
            let t = i as f32 / 100.0;
            let x = 3.0 * (1.0 - t).powi(2) * t * x1 + 3.0 * (1.0 - t) * t * t * x2 + t.powi(3);
            let y = 3.0 * (1.0 - t).powi(2) * t * y1 + 3.0 * (1.0 - t) * t * t * y2 + t.powi(3);
            let expected = if x1 == 0.0 && x2 == 0.0 {
                (1.0 - (1.0 - (x as f64).cbrt()).powi(3)) as f32
            } else if x1 == 1.0 && x2 == 1.0 {
                (1.0 - (1.0 - x as f64).cbrt()).powi(3) as f32
            } else {
                y
            };
            assert!(
                (easing.value(x) - expected).abs() < 0.00001,
                "{x}: {} != {expected}",
                easing.value(x)
            );
        }
    }
    for y in [-f32::MAX, f32::MAX] {
        let easing = Easing([1.0 / 3.0, y, 2.0 / 3.0, y]);
        assert_eq!(easing.value(0.0), 0.0);
        assert_eq!(easing.value(1.0), 1.0);
        assert!(easing.value(0.5).is_finite());
    }
    assert!(Easing([0.2, 1.5, 0.8, 1.5]).value(0.5) > 1.0);
}

#[test]
fn spring_sizes_stay_nonnegative_and_resize_snaps() {
    let (mut tree, mut context) = tree(Size::uniform(100.0));
    let build = |extent| {
        move |ui: Ui<'_>| {
            let mut column = ui.layout(Column);
            let mut child = column.child().ui();
            child.motion(Motion::new(Spring::new(0.250, 0.4)).size());
            let id = child.id();
            child.insert(Fill('X', Size::uniform(extent)));
            id
        }
    };
    let node = render_inputs(&mut tree, &mut context, Duration::ZERO, [], build(1.0));
    render_inputs(&mut tree, &mut context, Duration::ZERO, [], build(0.0));
    render_inputs(&mut tree, &mut context, Duration::from_millis(125), [], build(0.0));
    assert_eq!(tree.area(node).unwrap().size(), Size::ZERO);
    tree.set_size(Size::uniform(200.0));
    render_inputs(&mut tree, &mut context, Duration::from_millis(130), [], build(3.0));
    assert_eq!(tree.area(node).unwrap().size(), Size::uniform(3.0));
    render_inputs(&mut tree, &mut context, Duration::from_secs(1), [], build(3.0));
    assert_eq!(tree.area(node).unwrap().size(), Size::uniform(3.0));
    assert_eq!(tree.next_wake(), None);
}

#[test]
fn reparented_motion_continues_from_its_screen_position() {
    let card = 1001;
    // an instant motion lands in the new column at once
    for (animation, positions) in [
        (
            Animation::Tween(Tween::new(1.0, Easing::LINEAR)),
            [0.0, 0.0, 10.0, 20.0],
        ),
        (
            Animation::Tween(Tween::new(0.0, Easing::LINEAR)),
            [0.0, 20.0, 20.0, 20.0],
        ),
        (Animation::Spring(Spring::new(0.0, 0.3)), [0.0, 20.0, 20.0, 20.0]),
    ] {
        let (mut tree, mut context) = tree(Size::uniform(40.0));
        let motion = Motion::new(animation).position();
        // the card moves from the first column to the second without moving within either
        for ((millis, column), x) in [(0, 0), (0, 1), (500, 1), (1000, 1)].into_iter().zip(positions) {
            render_inputs(
                &mut tree,
                &mut context,
                Duration::from_millis(millis),
                [],
                |ui: Ui<'_>| {
                    let mut board = ui.layout(Rects);
                    let scope = Scope::ROOT;
                    for index in 0..2 {
                        let mut parent = board
                            .child()
                            .item(Rect::new(index as f32 * 20.0, 0.0, 10.0, 10.0))
                            .layout(Fixed(Size::uniform(10.0)));
                        if index == column {
                            parent
                                .child()
                                .key(scope, card)
                                .ui()
                                .motion(motion)
                                .insert(Fill('C', Size::uniform(2.0)));
                        }
                    }
                },
            );
            assert_eq!(
                tree.find(Scope::ROOT, card).and_then(|id| tree.area(id)),
                Some(Rect::new(x, 0.0, 2.0, 2.0))
            );
        }
    }
}

#[test]
fn intervals_count_pause_and_reset() {
    let (mut tree, mut context) = tree(Size::uniform(1.0));

    #[derive(Clone, Copy)]
    enum Action {
        None,
        Pause,
        Resume,
        Reset,
    }

    for (millis, action, count, fired, paused, wake) in [
        (0, Action::None, 0, false, false, Some(500)),
        (500, Action::None, 1, true, false, Some(1000)),
        (1100, Action::None, 2, true, false, Some(1500)),
        // resetting counts from now
        (1200, Action::Reset, 0, false, false, Some(1700)),
        (1500, Action::Pause, 0, false, true, None),
        (2500, Action::None, 0, false, true, None),
        (2500, Action::Resume, 0, false, false, Some(2700)),
        (2700, Action::None, 1, true, false, Some(3200)),
        (2800, Action::Pause, 1, false, true, None),
        (2900, Action::Reset, 0, false, true, None),
        (3500, Action::None, 0, false, true, None),
        (3500, Action::Resume, 0, false, false, Some(4000)),
        (4000, Action::None, 1, true, false, Some(4500)),
    ] {
        let mut step = |action| {
            render_inputs(
                &mut tree,
                &mut context,
                Duration::from_millis(millis),
                [],
                |ui: Ui<'_>| {
                    let mut blink = ui.interval(Duration::from_millis(500));
                    let mut root = ui.layout(());
                    root.child().insert(());
                    match action {
                        Action::None => {}
                        Action::Pause => blink.set_paused(true),
                        Action::Resume => blink.set_paused(false),
                        Action::Reset => blink.reset(),
                    }
                    (blink.count(), blink.fired(), blink.paused())
                },
            )
        };
        assert_eq!(step(action), (count, fired, paused), "{millis}ms");
        // once settled only the next period wakes
        step(Action::None);
        assert_eq!(tree.next_wake(), wake.map(Duration::from_millis), "{millis}ms");
    }
}

#[test]
fn lifted_motion_paints_above_while_moving() {
    let card = 1001;
    let (mut tree, mut context) = tree(Size::uniform(40.0));
    let motion = Motion::new(Tween::new(1.0, Easing::LINEAR)).position().lift(Id::ROOT);
    // the card moves into the first column, under the second until lifted
    for (millis, column, lifted) in [(0, 1, false), (0, 0, true), (1000, 0, false)] {
        render_inputs(
            &mut tree,
            &mut context,
            Duration::from_millis(millis),
            [],
            |ui: Ui<'_>| {
                let mut board = ui.layout(Rects);
                let scope = Scope::ROOT;
                for index in 0..2 {
                    let mut parent = board
                        .child()
                        .item(Rect::new(index as f32 * 20.0, 0.0, 10.0, 10.0))
                        .layout(Fixed(Size::uniform(10.0)));
                    if index == 1 {
                        parent.insert(Fill('B', Size::ZERO));
                    }
                    if index == column {
                        parent
                            .child()
                            .key(scope, card)
                            .ui()
                            .motion(motion)
                            .insert(Fill('C', Size::uniform(2.0)));
                    }
                }
            },
        );
        let order: Vec<char> = context
            .commands
            .iter()
            .filter_map(|command| match command {
                Paint(glyph, _) => Some(*glyph),
                _ => None,
            })
            .collect();
        let expected = match (column, lifted) {
            (1, _) => ['B', 'C'],
            (_, true) => ['B', 'C'],
            _ => ['C', 'B'],
        };
        assert_eq!(order, expected, "{millis}ms column {column}");
    }
}

#[test]
fn motion_within_a_parent_does_not_lift() {
    let (mut tree, mut context) = tree(Size::uniform(40.0));
    let motion = Motion::new(Tween::new(1.0, Easing::LINEAR)).position().lift(Id::ROOT);
    // the card slides down its column while the next column still paints over it
    for (millis, gap) in [(0, 0.0), (0, 5.0), (500, 5.0)] {
        render_inputs(
            &mut tree,
            &mut context,
            Duration::from_millis(millis),
            [],
            |ui: Ui<'_>| {
                let mut board = ui.layout(Rects);
                board
                    .child()
                    .item(Rect::new(0.0, 0.0, 10.0, 10.0))
                    .layout(Column)
                    .child()
                    .item(gap)
                    .ui()
                    .motion(motion)
                    .insert(Fill('C', Size::uniform(2.0)));
                board
                    .child()
                    .item(Rect::new(0.0, 0.0, 10.0, 10.0))
                    .insert(Fill('B', Size::ZERO));
            },
        );
        // the slide is still running, so a lift would show
        assert!(gap == 0.0 || tree.next_wake().is_some());
        let order: Vec<char> = context
            .commands
            .iter()
            .filter_map(|command| match command {
                Paint(glyph, _) => Some(*glyph),
                _ => None,
            })
            .collect();
        assert_eq!(order, ['C', 'B'], "{millis}ms gap {gap}");
    }
}
