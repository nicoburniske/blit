use core::time::Duration;

use crate::{
    Scalar,
    animation::{Animation, Spring, Tween, solve},
    math,
};

/// continuous motion with snapped output
#[derive(Clone, Debug)]
pub struct Animator<T, const N: usize> {
    pub values: [T; N],
    pub targets: [T; N],
    pub active: [bool; N],
    pub kind: Kind<N>,
}

impl<T: Scalar, const N: usize> Animator<T, N> {
    pub fn new(values: [T; N], animation: impl Into<Animation>) -> Self {
        Self {
            values,
            targets: values,
            active: [false; N],
            kind: Kind::new(animation.into(), [0.0; N], [0.0; N], 0),
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.iter().any(|active| *active)
    }

    /// when the active curve starts moving, which is still ahead while delayed
    pub fn start_time(&self) -> Option<u64> {
        let (Kind::Tween { time, .. } | Kind::Spring { time, .. }) = self.kind;
        self.is_active().then_some(time)
    }

    pub fn advance(
        &mut self,
        targets: [T; N],
        enabled: [bool; N],
        animation: impl Into<Animation>,
        now: Duration,
        commit: bool,
    ) -> ([T; N], [bool; N]) {
        let mut animation = animation.into();
        // normalize motion params
        let (delay, restart) = match &mut animation {
            Animation::Tween(tween) => {
                tween.duration = tween.duration.max(0.0);
                tween.delay = tween.delay.max(0.0);
                (tween.delay, tween.restart)
            }
            Animation::Spring(spring) => {
                spring.duration = spring.duration.max(0.0);
                spring.delay = spring.delay.max(0.0);
                for value in [&mut spring.bounce, &mut spring.rest_distance, &mut spring.rest_speed] {
                    if !value.is_finite() {
                        *value = 0.0;
                    }
                }
                spring.bounce = spring.bounce.clamp(-0.999, 1.0);
                spring.rest_distance = spring.rest_distance.max(f32::EPSILON);
                spring.rest_speed = spring.rest_speed.max(f32::EPSILON);
                (spring.delay, spring.restart)
            }
        };
        let instant = animation.is_instant();
        let now = now.as_nanos() as u64;
        // delay and restart shape the next launch, so changing them alone does not retarget
        let mut previous_animation = self.kind.animation();
        match (&mut previous_animation, animation) {
            (Animation::Tween(previous), Animation::Tween(tween)) => {
                (previous.delay, previous.restart) = (tween.delay, tween.restart);
            }
            (Animation::Spring(previous), Animation::Spring(spring)) => {
                (previous.delay, previous.restart) = (spring.delay, spring.restart);
            }
            _ => {}
        }
        // at rest on unchanged targets nothing can change
        let changed = previous_animation != animation;
        if !self.is_active() && self.targets == targets && self.values == targets && !changed {
            return (targets, [false; N]);
        }
        let (displacement, mut velocity, mut active) = self.sample(now);
        let retarget = changed || (0..N).any(|i| enabled[i] && targets[i] != self.targets[i]);
        let start = core::array::from_fn(|i| targets[i].delta(self.targets[i]) + displacement[i]);
        let values = core::array::from_fn(|i| {
            if !enabled[i] || instant {
                targets[i]
            } else {
                self.targets[i].offset(displacement[i])
            }
        });
        if retarget {
            for i in 0..N {
                if restart || delay > 0.0 {
                    velocity[i] = 0.0;
                }
                active[i] = start[i] != 0.0 || velocity[i] != 0.0;
            }
        }
        for i in 0..N {
            active[i] &= enabled[i] && !instant;
        }
        if commit {
            if retarget {
                let time = now.saturating_add((f64::from(delay) * 1e9) as u64);
                self.kind = Kind::new(animation, start, velocity, time);
            }
            self.values = values;
            self.targets = targets;
            self.active = active;
            let (Kind::Tween {
                displacement, velocity, ..
            }
            | Kind::Spring {
                displacement, velocity, ..
            }) = &mut self.kind;
            for (i, enabled) in enabled.into_iter().enumerate() {
                if !enabled || instant {
                    displacement[i] = 0.0;
                    velocity[i] = 0.0;
                }
            }
        }
        (values, active)
    }

    /// moves `channel` `amount` away from its target and animates it back
    pub fn displace(&mut self, channel: usize, amount: f32, now: Duration) {
        let now = now.as_nanos() as u64;
        let (Kind::Tween { time, .. } | Kind::Spring { time, .. }) = self.kind;
        // resampling a curve that has not started would read its own launch velocity and drop its delay
        if time < now || !self.is_active() {
            let (displacement, velocity, _) = self.sample(now);
            let animation = self.kind.animation();
            let (Animation::Tween(Tween { delay, .. }) | Animation::Spring(Spring { delay, .. })) = animation;
            let time = now.saturating_add((f64::from(delay) * 1e9) as u64);
            self.kind = Kind::new(animation, displacement, velocity, time);
        }
        let (Kind::Tween { displacement, .. } | Kind::Spring { displacement, .. }) = &mut self.kind;
        displacement[channel] += amount;
        self.values[channel] = self.targets[channel].offset(displacement[channel]);
        self.active[channel] = true;
    }

    /// launches `channel` now from its current value at `velocity` in units per second, ending any delay
    pub fn set_velocity(&mut self, channel: usize, velocity: f32, now: Duration) {
        // an instant animation has no motion to launch
        if self.kind.animation().is_instant() {
            return;
        }
        let now = now.as_nanos() as u64;
        let (displacement, mut launch, _) = self.sample(now);
        launch[channel] = if velocity.is_finite() { velocity } else { 0.0 };
        self.kind = Kind::new(self.kind.animation(), displacement, launch, now);
        self.active[channel] = displacement[channel] != 0.0 || launch[channel] != 0.0;
    }

    pub fn clamp(&mut self, channel: usize, min: T, max: T, now: Duration) -> T {
        let value = self.values[channel].clamp(min, max);
        if value != self.values[channel] {
            self.values[channel] = value;
            let target = self.targets[channel];
            if (value == min && target < min) || (value == max && target > max) {
                self.targets[channel] = value;
                self.active[channel] = false;
            }
            if let Kind::Spring { spring, .. } = self.kind {
                let time = now.as_nanos() as u64;
                let (mut displacement, mut velocity, _) = self.sample(time);
                displacement[channel] = self.targets[channel].delta(value);
                velocity[channel] = 0.0;
                self.kind = Kind::Spring {
                    spring,
                    displacement,
                    velocity,
                    time,
                };
            }
        }
        value
    }
}

impl<T: Scalar, const N: usize> Animator<T, N> {
    // the curve at `now` with resting channels zeroed
    fn sample(&self, now: u64) -> ([f32; N], [f32; N], [bool; N]) {
        if !self.is_active() {
            return ([0.0; N], [0.0; N], [false; N]);
        }
        let (mut displacement, mut velocity, mut active) = self.kind.sample(now);
        for i in 0..N {
            if !self.active[i] {
                displacement[i] = 0.0;
                velocity[i] = 0.0;
                active[i] = false;
            }
        }
        (displacement, velocity, active)
    }
}

#[derive(Clone, Debug)]
pub enum Kind<const N: usize> {
    Tween {
        tween: Tween,
        displacement: [f32; N],
        velocity: [f32; N],
        time: u64,
    },
    Spring {
        spring: Spring,
        displacement: [f32; N],
        velocity: [f32; N],
        time: u64,
    },
}

impl<const N: usize> Kind<N> {
    pub fn animation(&self) -> Animation {
        match self {
            Self::Tween { tween, .. } => Animation::Tween(*tween),
            Self::Spring { spring, .. } => Animation::Spring(*spring),
        }
    }

    fn new(animation: Animation, displacement: [f32; N], velocity: [f32; N], time: u64) -> Self {
        match animation {
            Animation::Tween(tween) => Self::Tween {
                tween,
                displacement,
                velocity,
                time,
            },
            Animation::Spring(spring) => Self::Spring {
                spring,
                displacement,
                velocity,
                time,
            },
        }
    }

    #[inline]
    fn sample(&self, now: u64) -> ([f32; N], [f32; N], [bool; N]) {
        let (Self::Tween {
            displacement,
            velocity,
            time,
            ..
        }
        | Self::Spring {
            displacement,
            velocity,
            time,
            ..
        }) = self;
        // a delayed curve holds still at its start
        if now < *time {
            return (
                *displacement,
                [0.0; N],
                core::array::from_fn(|i| displacement[i] != 0.0 || velocity[i] != 0.0),
            );
        }
        match self {
            Self::Tween {
                tween,
                displacement: initial,
                velocity: launch,
                time,
            } => {
                let elapsed = (now - *time) as f64 / 1e9;
                let seconds = f64::from(tween.duration);
                if elapsed >= seconds {
                    return ([0.0; N], [0.0; N], [false; N]);
                }
                let progress = (elapsed / seconds) as f32;
                let remaining = 1.0 - progress;
                let [x1, y1, x2, y2] = tween.easing.0;
                let (amount, speed) = if x1 == y1 && x2 == y2 {
                    (progress, 1.0)
                } else {
                    // capped so a vertical tangent stays finite
                    const MAX_SLOPE: f64 = 1000.0;
                    let t = solve(tween.easing, progress);
                    let linear_time = x1 == 1.0 / 3.0 && x2 == 2.0 / 3.0;
                    let [x1, y1, x2, y2] = [x1, y1, x2, y2].map(f64::from);
                    let (cx, cy) = (3.0 * x1, 3.0 * y1);
                    let (bx, by) = (3.0 * (x2 - x1) - cx, 3.0 * (y2 - y1) - cy);
                    let (ax, ay) = (1.0 - cx - bx, 1.0 - cy - by);
                    let dx = (3.0 * ax * t + 2.0 * bx) * t + cx;
                    let dy = (3.0 * ay * t + 2.0 * by) * t + cy;
                    let slope = if linear_time {
                        dy
                    } else if dx > 0.0 {
                        dy / dx
                    } else if t == 0.0 && y1 == 0.0 && x2 > 0.0 {
                        y2 / x2
                    } else if t == 1.0 && y2 == 1.0 && x1 < 1.0 {
                        (1.0 - y1) / (1.0 - x1)
                    } else if dy == 0.0 {
                        0.0
                    } else {
                        dy.signum() * MAX_SLOPE
                    };
                    let amount = ((ay * t + by) * t + cy) * t;
                    (amount as f32, slope.clamp(-MAX_SLOPE, MAX_SLOPE) as f32)
                };
                let a = 1.0 - amount;
                let b = elapsed as f32 * remaining * remaining;
                let c = -speed / seconds as f32;
                let d = remaining * (1.0 - 3.0 * progress);
                let (mut displacement, mut velocity, mut active) = ([0.0; N], [0.0; N], [false; N]);
                for i in 0..N {
                    displacement[i] = a * initial[i] + b * launch[i];
                    velocity[i] = c * initial[i] + d * launch[i];
                    active[i] = initial[i] != 0.0 || launch[i] != 0.0;
                }
                (displacement, velocity, active)
            }
            Self::Spring {
                spring,
                displacement: initial,
                velocity: launch,
                time,
            } => {
                let elapsed = (now - *time) as f64 / 1e9;
                let omega = core::f64::consts::TAU / f64::from(spring.duration);
                let bounce = spring.bounce as f64;
                let damping = if bounce >= 0.0 {
                    1.0 - bounce
                } else {
                    1.0 / (1.0 + bounce)
                };
                let decay = damping * omega;
                let discriminant = damping * damping - 1.0;
                let (cosine, sine) = if discriminant == 0.0 {
                    let envelope = math::exp(-omega * elapsed);
                    (envelope, elapsed * envelope)
                } else if discriminant < 0.0 {
                    let frequency = omega * math::sqrt(-discriminant);
                    let (sine, cosine) = math::sin_cos(frequency * elapsed);
                    let envelope = math::exp(-decay * elapsed);
                    (envelope * cosine, envelope * sine / frequency)
                } else {
                    let root = math::sqrt(discriminant);
                    let frequency = omega * root;
                    let slow = math::exp(-omega / (damping + root) * elapsed);
                    let fast = math::exp(-(decay + frequency) * elapsed);
                    // exp_m1 precision is unneeded for f32 output
                    let sine = slow * (1.0 - math::exp(-2.0 * frequency * elapsed)) / (2.0 * frequency);
                    ((slow + fast) * 0.5, sine)
                };
                let [a, b, c, d] = [
                    (cosine + decay * sine) as f32,
                    sine as f32,
                    (-omega * omega * sine) as f32,
                    (cosine - decay * sine) as f32,
                ];
                let (mut displacement, mut velocity, mut active) = ([0.0; N], [0.0; N], [false; N]);
                for i in 0..N {
                    let position = a * initial[i] + b * launch[i];
                    let speed = c * initial[i] + d * launch[i];
                    active[i] = (initial[i] != 0.0 || launch[i] != 0.0)
                        && (elapsed == 0.0 || position.abs() > spring.rest_distance || speed.abs() > spring.rest_speed);
                    if active[i] {
                        displacement[i] = position;
                        velocity[i] = speed;
                    }
                }
                (displacement, velocity, active)
            }
        }
    }
}
