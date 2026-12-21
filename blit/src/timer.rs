use crate::*;

/// a clock from [`Ui::timer`] or [`Ui::interval`]
pub struct Timer<'a> {
    timers: &'a CallTable<TimerState>,
    index: usize,
    now: u64,
}

impl Timer<'_> {
    /// fraction of the current period elapsed in `0..=1`
    ///
    /// while running, wakes after `interval` or at the period end, whichever is sooner
    pub fn phase(&self, interval: Duration) -> f32 {
        let now = self.now;
        let interval = interval.as_nanos().min(u64::MAX as u128) as u64;
        self.timers.with_mut(self.index, |state| {
            state.due = state.due.min(now.saturating_add(interval));
            if state.once && state.count != 0 {
                return 1.0;
            }
            if state.period == 0 {
                return 0.0;
            }
            let remaining = if state.paused {
                state.next
            } else {
                state.next.saturating_sub(now)
            };
            (state.period.saturating_sub(remaining) as f64 / state.period as f64) as f32
        })
    }

    /// whole periods since the timer started, at most one for [`Ui::timer`]
    pub fn count(&self) -> u32 {
        self.timers.with(self.index, |state| state.count)
    }

    /// true if this frame completed a period
    pub fn fired(&self) -> bool {
        self.timers.with(self.index, |state| state.fired)
    }

    /// whether the timer is paused
    pub fn paused(&self) -> bool {
        self.timers.with(self.index, |state| state.paused)
    }

    /// pauses or resumes the timer without losing its elapsed time
    pub fn set_paused(&mut self, paused: bool) {
        let now = self.now;
        self.timers.with_mut(self.index, |state| {
            if state.paused == paused {
                return;
            }
            state.next = if paused {
                state.next.saturating_sub(now)
            } else {
                now.saturating_add(state.next)
            };
            state.paused = paused;
        });
    }

    /// restarts the timer from zero without changing whether it is paused
    pub fn reset(&mut self) {
        let now = self.now;
        self.timers.with_mut(self.index, |state| state.reset(now));
    }
}

//
// internals
//

// times are in nanoseconds
pub struct TimerState {
    // next deadline while running, remaining time while paused
    next: u64,
    period: u64,
    // earliest wake requested by phase this frame
    due: u64,
    count: u32,
    once: bool,
    paused: bool,
    fired: bool,
}

impl TimerState {
    #[inline(never)]
    pub fn update<'a>(
        timers: &'a CallTable<Self>,
        now: Duration,
        target: Id,
        period: Duration,
        once: bool,
        location: &'static Location<'static>,
    ) -> Timer<'a> {
        // not clamped as time since startup cannot reach u64 nanoseconds
        let now = now.as_nanos() as u64;
        let period = period.as_nanos().min(u64::MAX as u128) as u64;
        let index = timers.resolve(Call::new(target, location), || Self {
            next: now.saturating_add(period),
            period,
            due: u64::MAX,
            count: 0,
            once,
            paused: false,
            fired: false,
        });
        timers.with_mut(index, |timer| {
            // a changed period or repetition starts over while keeping pause state
            if timer.period != period || timer.once != once {
                timer.period = period;
                timer.once = once;
                timer.reset(now);
            }
            timer.due = u64::MAX;
            timer.fired = timer.is_running() && now >= timer.next;
            if timer.fired {
                let periods = if once { 1 } else { (now - timer.next) / period + 1 };
                timer.count = timer.count.saturating_add(periods.min(u32::MAX as u64) as u32);
                timer.next = timer.next.saturating_add(periods.saturating_mul(period));
            }
        });
        Timer { timers, index, now }
    }

    /// when this timer next needs a frame
    pub fn next_wake(&self) -> Option<u64> {
        self.is_running().then_some(self.next.min(self.due))
    }
}

impl TimerState {
    fn is_running(&self) -> bool {
        !self.paused && if self.once { self.count == 0 } else { self.period != 0 }
    }

    fn reset(&mut self, now: u64) {
        self.next = if self.paused {
            self.period
        } else {
            now.saturating_add(self.period)
        };
        self.count = 0;
        self.fired = false;
    }
}
