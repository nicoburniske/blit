use alloc::vec::Vec;
use core::{ops::Range, time::Duration};

use blit::{
    Animation, Axis, Constraints, Container, Context, Id, Key, Layout, LayoutCx, Point, Rect, Scalar, Scope, Size, Ui,
    internal::animator::Animator,
};

use super::{
    ScrollBar, ScrollbarInput, TRACK, ThumbPlace, ThumbProgress, content_input, content_motion, scrollbar_input,
};

blit::builder! {
    /// use for large lists with variable or unknown row extents
    /// measures a bounded viewport window and estimates remaining extents
    /// rows must have positive finite extents along the axis
    /// an absent count scrolls indefinitely with a thumb covering the explored range
    pub struct ScrollList<'a, T: Scalar> {
        new(state: &'a mut ScrollListState<T>),
        axis: Axis = Axis::Vertical,
        #[into]
        count: Option<usize> = None,
        #[into]
        animation: Animation = Animation::default(),
        scroll_speed: f32 = 1.0,
        inertia_friction: f32 = 2.5,
        minimum_thumb_extent: T = T::from_f32(1.0),
        /// scrollbars cover the content instead of taking space beside it
        floating: bool = false,
    }
}

impl<'state, T: Scalar> ScrollList<'state, T> {
    /// starts the list in `ui`, whose rows then come from [`ScrollListRows::next`]
    pub fn begin<'ui, C>(self, mut ui: Ui<'ui, C>) -> ScrollListRows<'state, 'ui, C>
    where
        C: Context<Scalar = T>,
    {
        let Self {
            state,
            axis,
            count,
            animation,
            scroll_speed,
            inertia_friction,
            minimum_thumb_extent,
            floating,
        } = self;
        let viewport = ui.area();
        let size = viewport.map_or(ui.screen().size(), |area| area.size());
        let extent = axis.extent(size);
        let overscan = extent.repeat(VIEWPORTS);
        let motion = content_input(&mut ui, axis, !state.inertia.tracking && state.inertia.velocity != 0.0);
        // the scrollbar and the rows key into scopes of their own, so no row key meets a part
        let (parts, rows) = (ui.scope(), ui.scope());
        let (thumb_active, scrollbar) = scrollbar_input(&mut state.inertia, &mut ui, parts, axis, extent);
        if motion.active || motion.deactivated || motion.delta != Point::ZERO || scrollbar.is_some() {
            state.request = Request::default();
        }
        let movement = match scrollbar {
            None => content_motion(
                &mut state.inertia,
                &mut ui,
                axis,
                scroll_speed,
                inertia_friction,
                motion,
            ),
            Some(_) => 0.0,
        };
        if viewport.is_none() {
            ui.discard_frame();
        }
        let row = state.sample.get(state.visible.start).copied();
        let current = state.first as f64
            + row.map_or(0.0, |row| {
                (state.within.to_f32() / row.extent.to_f32()).clamp(0.0, 1.0) as f64
            });
        let (request_delta, request_seek) = advance_request(state, ui.time(), animation, count, overscan, current);
        let row = state.sample.get(state.visible.start).copied();
        // treat large offsets into an unmeasured window as movement so the existing seek logic estimates the row
        let mut extra_delta = request_delta;
        if state.sample.is_empty() && state.within.to_f32().abs() > overscan.to_f32() {
            extra_delta = state.within.endpoint(extra_delta);
            state.within = T::ZERO;
        }
        let delta = {
            let delta: T = state.inertia.pixel_delta(movement);
            let delta = delta.endpoint(extra_delta);
            if delta.to_f32().abs() > overscan.to_f32() && state.average == 0.0 {
                // wait for the initial extents before estimating a large jump
                state.request.target = Goal::Delta(delta.to_f32());
                state.request.applied = 0.0;
                state.request.animator = None;
                T::ZERO
            } else {
                delta
            }
        };
        if !matches!(state.request.target, Goal::None) {
            ui.request_frame();
        }
        let seek = match scrollbar {
            None | Some(ScrollbarInput::Idle | ScrollbarInput::Thumb(0.0)) => request_seek.or_else(|| {
                if delta.to_f32().abs() > overscan.to_f32()
                    && state.average > 0.0
                    && !row.zip(state.sample.last()).is_some_and(|(row, last)| {
                        let offset = row.top.endpoint(state.within).endpoint(delta);
                        offset >= T::ZERO && offset <= last.top.endpoint(last.extent)
                    })
                {
                    Some((current + delta.to_f32() as f64 / state.average as f64).max(0.0))
                } else {
                    None
                }
            }),
            Some(ScrollbarInput::Thumb(value) | ScrollbarInput::Track(value)) => {
                state.inertia.remainder = 0.0;
                let offset = row.map_or(T::ZERO, |row| row.top.endpoint(state.within));
                let (position, visible) = metrics(state, count, extent, offset);
                let total = count.map_or(state.scrollbar.explored, |count| count as f64);
                let maximum = (total - visible).max(0.0);
                let previous = if count.is_some() {
                    position
                } else {
                    state.scrollbar.position
                };
                let position = if matches!(scrollbar, Some(ScrollbarInput::Track(_))) {
                    value as f64 * maximum
                } else {
                    (previous + value as f64 * maximum).clamp(0.0, maximum)
                };
                Some(match count {
                    Some(count) if position == maximum => count as f64,
                    Some(_) => position,
                    None if position == 0.0 => 0.0,
                    None => (current + position - previous).max(0.0),
                })
            }
        };
        let direction = seek.map_or(delta.to_f32() as f64, |position| position - current);
        if let Some(position) = seek {
            state.first = position as usize;
            state.within = T::ZERO;
        }
        state.first = state.first.min(count.unwrap_or(usize::MAX).saturating_sub(1));
        let anchor = Anchor {
            index: state.first,
            within: state.within,
            delta,
            fraction: seek.map(|position| (position - state.first as f64).clamp(0.0, 1.0) as f32),
        };
        // the track sized the gutter last frame
        let cross = axis.other();
        let gutter = match floating {
            true => T::ZERO,
            false => {
                let track = ui.resolve(parts, TRACK);
                ui.node(track).area().map_or(T::ZERO, |area| cross.extent(area.size()))
            }
        };
        let width = (cross.extent(size) - gutter).max(T::ZERO);
        let bounds = Constraints::new().axis(cross, width);
        ui.clip();
        let content = ui.layout(VirtualLayout {
            axis,
            anchor,
            count,
            size,
            floating,
        });
        state.sample.clear();
        let list = List {
            state,
            content,
            parts,
            rows,
            axis,
            count,
            anchor,
            size,
            bounds,
            viewport,
            movement,
            direction,
            minimum: minimum_thumb_extent,
            thumb_active,
            window: Window {
                first: anchor.index,
                end: anchor.index,
                within: anchor.within,
                ..Window::default()
            },
            pending: None,
            phase: Phase::Down,
            progress: None,
        };
        ScrollListRows {
            list,
            keys: |index| index,
        }
    }
}

/// the rows of a [`ScrollList`], measured as they are built
///
/// rows are keyed by their index unless [`ScrollListRows::keys`] names them.
/// finish with [`ScrollListRows::scrollbar`] to draw a scrollbar
pub struct ScrollListRows<'state, 'ui, C: Context, K = fn(usize) -> usize> {
    list: List<'state, 'ui, C>,
    keys: K,
}

impl<'state, 'ui, C: Context, K> ScrollListRows<'state, 'ui, C, K> {
    /// the next row to build and its index, until the viewport is covered
    #[allow(clippy::should_implement_trait)]
    pub fn next<O: Key>(&mut self) -> Option<(usize, Ui<'_, C>)>
    where
        K: FnMut(usize) -> O,
    {
        self.list.next(&mut self.keys)
    }

    /// names the row at each index, so a row keeps its state as rows before it come and go
    pub fn keys<F, O>(self, keys: F) -> ScrollListRows<'state, 'ui, C, F>
    where
        F: FnMut(usize) -> O,
        O: Key,
    {
        ScrollListRows { list: self.list, keys }
    }

    /// builds the scrollbar once the rows are done
    pub fn scrollbar(&mut self) -> Option<ScrollBar<'_, C>> {
        self.list.finish();
        let progress = self.list.progress.filter(|progress| progress.visible_fraction < 1.0)?;
        let track = self
            .list
            .content
            .child()
            .key(self.list.parts, TRACK)
            .item(ListItem(Kind::Track))
            .ui();
        Some(ScrollBar {
            track,
            active: self.list.thumb_active,
            parts: self.list.parts,
            place: ThumbPlace {
                axis: self.list.axis,
                minimum: self.list.minimum,
                progress,
            },
        })
    }
}

// everything but the keys, which finishes state updates when dropped and so cannot be taken apart
struct List<'state, 'ui, C: Context> {
    state: &'state mut ScrollListState<C::Scalar>,
    content: Container<'ui, C, VirtualLayout<C::Scalar>>,
    parts: Scope,
    rows: Scope,
    axis: Axis,
    count: Option<usize>,
    anchor: Anchor<C::Scalar>,
    size: Size<C::Scalar>,
    bounds: Constraints<C::Scalar>,
    viewport: Option<Rect<C::Scalar>>,
    movement: f32,
    direction: f64,
    minimum: C::Scalar,
    thumb_active: bool,
    window: Window<C::Scalar>,
    // the row handed out last, measured on the next call
    pending: Option<(usize, Id)>,
    phase: Phase,
    progress: Option<ThumbProgress>,
}

impl<C: Context> List<'_, '_, C> {
    fn next<K: Key>(&mut self, key: impl FnOnce(usize) -> K) -> Option<(usize, Ui<'_, C>)> {
        if self.phase == Phase::Done {
            return None;
        }
        self.measure();
        let window = &self.window;
        let limit = self.count.unwrap_or(usize::MAX);
        let extent = self.axis.extent(self.size);
        let overscan = extent.repeat(VIEWPORTS);
        let index = if self.phase == Phase::Down
            && window.end < limit
            && (window.end == self.anchor.index || window.after_anchor < window.within.endpoint(overscan).max(extent))
        {
            window.end
        } else if window.first > 0
            && (-window.before_anchor > window.within
                || (window.end == limit && window.after_anchor.endpoint(window.before_anchor) < overscan))
        {
            self.phase = Phase::Up;
            window.first - 1
        } else {
            self.finish();
            return None;
        };
        let row = self
            .content
            .child()
            .key(self.rows, key(index))
            .item(ListItem(Kind::Row(index)))
            .ui();
        self.pending = Some((index, row.id()));
        Some((index, row))
    }

    // the row built since the last call joins the window
    fn measure(&mut self) {
        let Some((index, node)) = self.pending.take() else {
            return;
        };
        let extent = self.axis.extent(self.content.layout_child(node, self.bounds));
        assert!(
            extent.is_finite() && extent > C::Scalar::ZERO,
            "virtual list rows need a positive extent"
        );
        let top = self.window.push(self.anchor, index, extent);
        self.state.sample.push(Row { top, extent });
    }

    fn finish(&mut self) {
        if self.phase == Phase::Done {
            return;
        }
        self.measure();
        self.phase = Phase::Done;
        let state = &mut *self.state;
        let window = &self.window;
        let anchor = self.anchor;
        let count = self.count;
        let extent = self.axis.extent(self.size);
        let first = window.first;
        if first < anchor.index {
            state.sample.reverse();
            state.sample[anchor.index - first..].reverse();
            for row in &mut state.sample {
                row.top = row.top.endpoint(window.before_anchor);
            }
        }
        let content_extent = window.after_anchor.endpoint(window.before_anchor);
        let offset = window.offset(extent, count);
        if (first == 0 && offset == C::Scalar::ZERO && self.movement < 0.0)
            || (count == Some(window.end)
                && offset == (content_extent - extent).max(C::Scalar::ZERO)
                && self.movement > 0.0)
        {
            state.inertia.velocity = 0.0;
            state.inertia.remainder = 0.0;
        }
        state.visible = state
            .sample
            .partition_point(|row| row.top.endpoint(row.extent) <= offset)
            ..state.sample.partition_point(|row| row.top < offset.endpoint(extent));
        if let Some(row) = state.sample.get(state.visible.start) {
            state.first = first + state.visible.start;
            state.within = offset - row.top;
        } else {
            state.first = first;
            state.within = C::Scalar::ZERO;
        }
        if !state.sample.is_empty() {
            state.average = content_extent.to_f32() / state.sample.len() as f32;
            if state.scrollbar.scale == 0.0 {
                state.scrollbar.scale = state.average;
            }
        }
        let (position, visible) = metrics(state, count, extent, offset);
        let progress = {
            let scrollbar = &mut state.scrollbar;
            if position == 0.0 {
                scrollbar.position = 0.0;
            } else if self.direction > 0.0 || scrollbar.position == 0.0 {
                scrollbar.position = scrollbar.position.max(position);
            } else if self.direction < 0.0 {
                scrollbar.position = scrollbar.position.min(position);
            }
            // publish measurement corrections only while scrolling in that direction
            let position = if count.is_some() { position } else { scrollbar.position };
            scrollbar.explored = scrollbar.explored.max(position + visible * VIEWPORTS as f64);
            let total = count.map_or(scrollbar.explored, |count| count as f64);
            let scrollable = total - visible;
            ThumbProgress {
                position: if scrollable > 0.0 {
                    (position / scrollable) as f32
                } else {
                    0.0
                },
                visible_fraction: if total > 0.0 {
                    (visible / total).clamp(0.0, 1.0) as f32
                } else {
                    1.0
                },
            }
        };
        self.progress = Some(progress);
        if self.viewport.is_none() {
            // preserve the anchor until the viewport is known
            state.first = anchor.index;
            state.within = anchor.within.endpoint(anchor.delta);
            state.sample.clear();
            state.visible = 0..0;
        }
    }
}

impl<C: Context> Drop for List<'_, '_, C> {
    fn drop(&mut self) {
        self.finish();
    }
}

#[derive(Debug, Default)]
pub struct ScrollListState<T> {
    inertia: super::Inertia,
    request: Request<T>,

    // retain the viewport position when the window is replaced
    first: usize,
    within: T,

    // retain measurements only for the viewport window and estimate the rest
    sample: Vec<Row<T>>,
    visible: Range<usize>,
    average: f32,

    // fix the infinite scrollbar scale after the initial measurement
    scrollbar: ScrollbarState,
}

#[derive(Debug, Default)]
struct Request<T> {
    target: Goal<T>,
    animator: Option<Animator<f32, 1>>,
    applied: f32,
    remainder: f32,
}

#[derive(Clone, Copy, Debug, Default)]
enum Goal<T> {
    #[default]
    None,
    Delta(f32),
    Row {
        index: usize,
        offset: T,
    },
}

impl<T: Scalar> ScrollListState<T> {
    /// replaces the movement in pixels queued for the next build
    pub fn scroll_by(&mut self, amount: T) {
        self.inertia.stop();
        let target = match self.request.target {
            Goal::Delta(_) => self.request.applied + amount.to_f32(),
            _ => {
                self.request = Request::default();
                amount.to_f32()
            }
        };
        self.request.target = Goal::Delta(target);
    }

    /// scrolls to a list index and pixel offset
    /// - nearby offsets use exact row measurements
    /// - large offscreen offsets use estimated row extents
    pub fn scroll_to(&mut self, index: usize, offset: T) {
        self.inertia.stop();
        self.request = Request {
            target: Goal::Row { index, offset },
            ..Request::default()
        };
    }

    /// jumps immediately to a list index and pixel offset without animation
    pub fn jump_to(&mut self, index: usize, offset: T) {
        self.first = index;
        self.scrollbar.position = index as f64;
        self.within = offset;
        self.sample.clear();
        self.visible = 0..0;
        self.stop();
    }

    pub fn stop(&mut self) {
        self.inertia.stop();
        self.request = Request::default();
    }

    pub fn is_moving(&self) -> bool {
        !matches!(self.request.target, Goal::None) || self.inertia.velocity != 0.0
    }

    /// returns the row index and pixel offset
    pub fn position(&self) -> (usize, T) {
        (self.first, self.within)
    }
}

fn advance_request<T: Scalar>(
    state: &mut ScrollListState<T>,
    now: Duration,
    animation: Animation,
    count: Option<usize>,
    overscan: T,
    current: f64,
) -> (T, Option<f64>) {
    if let Goal::Row { index, offset } = state.request.target {
        let index = index.min(count.unwrap_or(usize::MAX).saturating_sub(1));
        if animation.is_instant() {
            state.jump_to(index, offset);
            return (T::ZERO, None);
        }
        if state.sample.is_empty() {
            return (T::ZERO, None);
        }
        // nearby targets convert to exact pixel deltas before starting a row space seek
        if state.request.animator.is_none()
            && let Some(first_row) = state.sample.get(state.visible.start)
            && let Some(window_first) = state.first.checked_sub(state.visible.start)
            && let Some(target_row) = index.checked_sub(window_first).and_then(|i| state.sample.get(i))
        {
            let current_top = first_row.top.endpoint(state.within);
            let target_top = target_row.top.endpoint(offset);
            state.request.target = Goal::Delta(target_top.to_f32() - current_top.to_f32());
        }
    }
    match state.request.target {
        Goal::None => (T::ZERO, None),
        Goal::Delta(target) => {
            if (target - state.request.applied).abs() > overscan.to_f32() && state.average == 0.0 {
                return (T::ZERO, None);
            }
            let request = &mut state.request;
            let animator = request
                .animator
                .get_or_insert_with(|| Animator::new([request.applied], Animation::default()));
            let (value, _) = animator.advance([target], [true], animation, now, true);
            let step = value[0] - request.applied + request.remainder;
            request.applied = value[0];
            let whole = if step == 0.0 { T::ZERO } else { T::from_f32(step) };
            request.remainder = step - whole.to_f32();
            if !animator.is_active() {
                *request = Request::default();
            }
            (whole, None)
        }
        Goal::Row { index, offset } => {
            let index = index.min(count.unwrap_or(usize::MAX).saturating_sub(1));
            let target = index as f64
                + if state.average > 0.0 {
                    offset.to_f32() as f64 / state.average as f64
                } else {
                    0.0
                };
            let request = &mut state.request;
            let animator = request
                .animator
                .get_or_insert_with(|| Animator::new([(current - target) as f32], Animation::default()));
            animator.advance([0.0], [true], animation, now, true);
            let min = -(target as f32);
            let max = count.map_or(f32::INFINITY, |count| (count.saturating_sub(1) as f64 - target) as f32);
            let remaining = animator.clamp(0, min, max, now);
            if animator.is_active() {
                (T::ZERO, Some((target + remaining as f64).max(0.0)))
            } else {
                state.jump_to(index, offset);
                (T::ZERO, None)
            }
        }
    }
}

#[derive(Clone, Copy)]
struct ListItem(Kind);

impl Default for ListItem {
    fn default() -> Self {
        Self(Kind::Row(0))
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Row(usize),
    Track,
}

const VIEWPORTS: usize = 2;

// rows extend forward from the anchor, then backward above it
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Down,
    Up,
    Done,
}

#[derive(Clone, Copy, Debug)]
struct Row<T> {
    top: T,
    extent: T,
}

#[derive(Clone, Copy)]
struct Anchor<T> {
    index: usize,
    within: T,
    delta: T,
    fraction: Option<f32>,
}

#[derive(Default)]
struct Window<T> {
    first: usize,
    end: usize,
    after_anchor: T,
    before_anchor: T,
    within: T,
}

impl<T: Scalar> Window<T> {
    // rows arrive forward from the anchor then backward
    fn push(&mut self, anchor: Anchor<T>, index: usize, extent: T) -> T {
        self.first = self.first.min(index);
        self.end = self.end.max(index + 1);
        if index == anchor.index {
            self.within = match anchor.fraction {
                Some(fraction) => T::from_f32(extent.to_f32() * fraction),
                None => anchor.within.min(extent).endpoint(anchor.delta),
            };
        }
        if index < anchor.index {
            self.before_anchor = self.before_anchor.endpoint(extent);
            -self.before_anchor
        } else {
            let top = self.after_anchor;
            self.after_anchor = self.after_anchor.endpoint(extent);
            top
        }
    }

    fn offset(&self, viewport: T, count: Option<usize>) -> T {
        let offset = self.within.endpoint(self.before_anchor);
        let offset = if self.first == 0 { offset.max(T::ZERO) } else { offset };
        if count == Some(self.end) {
            offset.min((self.after_anchor.endpoint(self.before_anchor) - viewport).max(T::ZERO))
        } else {
            offset
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct ScrollbarState {
    scale: f32,
    position: f64,
    explored: f64,
}

struct VirtualLayout<T> {
    axis: Axis,
    anchor: Anchor<T>,
    count: Option<usize>,
    size: Size<T>,
    floating: bool,
}

impl<C: Context<Scalar = T>, T: Scalar> Layout<C> for VirtualLayout<T> {
    type Item = ListItem;

    fn fit(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis) -> blit::Fit<T> {
        if axis == self.axis {
            let mut window = Window {
                first: self.anchor.index,
                end: self.anchor.index,
                ..Window::default()
            };
            for child in cx.children() {
                if let Kind::Row(index) = cx.item(child).0 {
                    let extent = cx.fit(child, axis).natural;
                    window.push(self.anchor, index, extent);
                }
            }
            let content_extent = window.after_anchor.endpoint(window.before_anchor);
            let natural = content_extent.endpoint(if self.count == Some(window.end) {
                T::ZERO
            } else {
                axis.extent(self.size)
            });
            blit::Fit::new(T::ZERO, natural)
        } else {
            let cross = axis.extent(self.size);
            if cross > T::ZERO {
                blit::Fit::new(T::ZERO, cross)
            } else {
                let mut max = blit::Fit::ZERO;
                for child in cx.children() {
                    if let Kind::Row(_) = cx.item(child).0 {
                        max = max.max(cx.fit(child, axis));
                    }
                }
                max
            }
        }
    }

    fn distribute(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis, extent: T) {
        let mut track = None;
        if axis == self.axis {
            let mut window = Window {
                first: self.anchor.index,
                end: self.anchor.index,
                ..Window::default()
            };
            for child in cx.children() {
                match cx.item(child).0 {
                    Kind::Row(index) => {
                        let row_extent = cx.set_extent(child, cx.fit(child, axis).natural);
                        window.push(self.anchor, index, row_extent);
                    }
                    Kind::Track => track = Some(child),
                }
            }
            let content_extent = window.after_anchor.endpoint(window.before_anchor);
            let offset = window.offset(extent, self.count);
            let mut positions = Window::default();
            for child in cx.children() {
                if let Kind::Row(index) = cx.item(child).0 {
                    let row_extent = axis.extent(cx.size(child));
                    let top = positions
                        .push(self.anchor, index, row_extent)
                        .endpoint(window.before_anchor)
                        - offset;
                    cx.set_offset(child, top);
                }
            }
            if offset < T::ZERO || content_extent - offset < extent && self.count != Some(window.end) {
                cx.request_frame();
            }
            if let Some(track) = track {
                cx.set_extent(track, extent);
                cx.set_offset(track, T::ZERO);
            }
        } else {
            for child in cx.children() {
                if let Kind::Track = cx.item(child).0 {
                    track = Some(child);
                }
            }
            let thickness = track.map_or(T::ZERO, |track| cx.fit(track, axis).natural.min(extent));
            let gutter = if self.floating { T::ZERO } else { thickness };
            let row_extent = (extent - gutter).max(T::ZERO);
            for child in cx.children() {
                if let Kind::Row(_) = cx.item(child).0 {
                    cx.set_extent(child, row_extent);
                    cx.set_offset(child, T::ZERO);
                }
            }
            if let Some(track) = track {
                let thickness = cx.set_extent(track, thickness);
                cx.set_offset(track, extent - thickness);
            }
        }
        if axis == Axis::Vertical && cx.size(cx.node()) != self.size {
            cx.request_frame();
        }
    }
}

fn metrics<T: Scalar>(state: &ScrollListState<T>, count: Option<usize>, extent: T, offset: T) -> (f64, f64) {
    let position_at = |index, offset: T| {
        state.sample.get(index).map_or(state.first as f64, |row: &Row<T>| {
            state.first as f64 + index as f64 - state.visible.start as f64
                + ((offset - row.top).to_f32() / row.extent.to_f32()).clamp(0.0, 1.0) as f64
        })
    };
    let position = position_at(state.visible.start, offset);
    let visible = if count.is_some() {
        position_at(state.visible.end.saturating_sub(1), offset.endpoint(extent)) - position
    } else {
        let scale = if state.scrollbar.scale > 0.0 {
            state.scrollbar.scale
        } else {
            state.average
        };
        extent.to_f32() as f64 / scale as f64
    };
    (position, visible)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use blit::{
        Scope, Slop, Tree,
        input::{Input, TouchPhase},
    };

    use super::*;
    use crate::test::{TestContext, pointer};

    #[test]
    fn shrinking_anchor_keeps_the_window_bounded() {
        for count in [Some(1_000_000), None] {
            let mut tree = Tree::new(Size::new(80.0, 50.0));
            let mut state = ScrollListState::default();
            let tall = |index| (index as u64, 10_000.0);
            settle_frame(&mut tree, &mut state, count, tall);
            state.scroll_by(5_000.0);
            settle_frame(&mut tree, &mut state, count, tall);
            settle_frame(&mut tree, &mut state, count, |index| (index as u64, 1.0));
            assert!(state.sample.len() <= 101);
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
            let mut state = ScrollListState::default();
            state.scroll_by(5_000_000.0);
            settle_frame(&mut tree, &mut state, count, |index| (index as u64, 10.0));
            assert_eq!(state.position().0, 500_000);
            state.scroll_by(1.0);
            state.scroll_by(5.0);
            render_frame(&mut tree, &mut state, count, Input::None, |index| (index as u64, 10.0));
            let (index, offset) = state.position();
            assert_eq!(offset, 5.0);
            state.scroll_to(index + 1, offset);
            let (area, _) = render_frame(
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
                let mut state = ScrollListState::default();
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
                    assert_eq!(state.position().0, 5);
                    assert_eq!(state.within, 0.0);
                }
            }
        }
    }

    #[test]
    fn variable_rows_keep_the_thumb_moving_with_the_scroll() {
        let mut tree = Tree::new(Size::new(80.0, 50.0));
        let mut state = ScrollListState::default();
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
                let mut state = ScrollListState::default();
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
        let mut state = ScrollListState::default();
        for _ in 0..2 {
            tree.build(
                &mut TestContext,
                Duration::ZERO,
                Input::None,
                |ui: Ui<'_, TestContext>| {
                    let mut list = ScrollList::new(&mut state).axis(Axis::Horizontal).count(10).begin(ui);
                    while let Some((index, mut row)) = list.next() {
                        row.constrain(Constraints::tight(Size::new(10.0, 20.0)));
                        row.layout(()).child().key(Scope::ROOT, index).insert(());
                    }
                },
            );
            tree.layout(&mut TestContext);
        }
        assert_eq!(
            tree.find(Scope::ROOT, 2usize).and_then(|id| tree.area(id)),
            Some(Rect::new(20.0, 0.0, 10.0, 20.0))
        );
    }

    #[test]
    fn animated_requests_settle_nearby_and_far() {
        let mut tree = Tree::new(Size::new(80.0, 50.0));
        let mut state = ScrollListState::default();
        let animation = blit::Tween::new(0.250, blit::Easing::LINEAR);
        let mut step = |state: &mut ScrollListState<f32>, millis| {
            tree.build(
                &mut TestContext,
                Duration::from_millis(millis),
                Input::None,
                |ui: Ui<'_, TestContext>| {
                    let mut list = ScrollList::new(state).count(1_000).animation(animation).begin(ui);
                    while let Some((_, mut row)) = list.next() {
                        row.constrain(Constraints::tight(Size::new(80.0, 10.0))).insert(());
                    }
                },
            );
            tree.layout(&mut TestContext);
        };
        step(&mut state, 0);
        step(&mut state, 0);

        // animated scroll_by
        state.scroll_by(100.0);
        step(&mut state, 0);
        step(&mut state, 125);
        assert_eq!(state.position(), (5, 0.0));
        assert!(state.is_moving());
        step(&mut state, 250);
        assert_eq!(state.position(), (10, 0.0));
        assert!(!state.is_moving());

        // nearby animated scroll_to (inside sample window)
        state.scroll_to(12, 4.0);
        step(&mut state, 250);
        step(&mut state, 375);
        assert_eq!(state.position(), (11, 2.0));
        step(&mut state, 500);
        assert_eq!(state.position(), (12, 4.0));
        assert!(!state.is_moving());

        // far animated scroll_to (outside sample window)
        state.scroll_to(500, 3.0);
        step(&mut state, 500);
        step(&mut state, 625);
        assert!(state.position().0 > 100 && state.position().0 < 500);
        assert!(state.is_moving());
        step(&mut state, 750);
        assert_eq!(state.position(), (500, 3.0));
        assert!(!state.is_moving());

        // jump_to skips animation
        state.jump_to(0, 0.0);
        step(&mut state, 750);
        assert_eq!(state.position(), (0, 0.0));
        assert!(!state.is_moving());
    }

    fn settle_frame(
        tree: &mut Tree<TestContext>,
        state: &mut ScrollListState<f32>,
        count: Option<usize>,
        row: impl Fn(usize) -> (u64, f32),
    ) -> (Option<Rect<f32>>, Option<Rect<f32>>) {
        for _ in 0..8 {
            let result = render_frame(tree, state, count, Input::None, &row);
            if tree.next_wake().is_none() {
                return result;
            }
        }
        panic!("virtual list did not converge");
    }

    fn render_frame(
        tree: &mut Tree<TestContext>,
        state: &mut ScrollListState<f32>,
        count: Option<usize>,
        input: Input<f32>,
        row: impl Fn(usize) -> (u64, f32),
    ) -> (Option<Rect<f32>>, Option<Rect<f32>>) {
        let mut thumb = None;
        tree.build(&mut TestContext, Duration::ZERO, input, |ui: Ui<'_, TestContext>| {
            let mut list = ScrollList::new(&mut *state)
                .count(count)
                .begin(ui)
                .keys(|index| row(index).0);
            while let Some((index, mut ui)) = list.next() {
                let (id, extent) = row(index);
                // a marker in the root scope covers the row so the tree can find it
                ui.constrain(Constraints::tight(Size::new(79.0, extent)));
                ui.layout(()).child().key(Scope::ROOT, id).insert(());
            }
            if let Some(mut bar) = list.scrollbar() {
                bar.track.fit(blit::Fit::exact(Size::uniform(1.0)));
                thumb = Some(bar.thumb().id());
            }
        });
        tree.layout(&mut TestContext);
        (
            tree.find(Scope::ROOT, row(state.position().0).0)
                .and_then(|id| tree.area(id)),
            thumb.and_then(|id| tree.area(id)),
        )
    }

    #[test]
    fn stopping_inertia_does_not_click_row() {
        let mut tree = Tree::<TestContext>::new(Size::new(80.0, 50.0));
        tree.set_slop(Slop::new().touch(6.0).mouse(2.0));
        let mut state = ScrollListState::<f32>::default();
        let mut time = Duration::ZERO;
        // whether a row or the parent was clicked, a parent horizontal drag started, the list is moving, its position and the thumb area
        let mut frame = |input| {
            time += Duration::from_millis(16);
            let (mut clicked, mut swiped, mut thumb) = (false, false, None);
            tree.build(&mut TestContext, time, input, |mut ui: Ui<'_, TestContext>| {
                swiped = ui.interact(crate::interact::drag().axis(Axis::Horizontal)).active;
                clicked = ui.interact(crate::interact::press()).clicked;
                let mut list = ScrollList::new(&mut state)
                    .count(100)
                    .begin(ui.layout(()).into_child().ui());
                while let Some((_, mut row)) = list.next() {
                    row.constrain(Constraints::tight(Size::new(79.0, 20.0)));
                    clicked |= row.interact(crate::interact::press()).clicked;
                    row.insert(());
                }
                if let Some(mut bar) = list.scrollbar() {
                    bar.track.fit(blit::Fit::exact(Size::uniform(1.0)));
                    thumb = Some(bar.thumb().id());
                }
            });
            tree.layout(&mut TestContext);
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
        let mut tree = Tree::<TestContext>::new(Size::new(200.0, 100.0));
        let mut state = ScrollListState::<f32>::default();
        let mut build = |mounted: bool| {
            let mut list_id = None;
            let mut passes = 0;
            tree.build(
                &mut TestContext,
                Duration::ZERO,
                Input::None,
                |ui: Ui<'_, TestContext>| {
                    passes += 1;
                    let mut row = ui.layout(crate::layout::flex::row());
                    row.child().ui().fit(blit::Fit::exact(Size::new(60.0, 100.0)));
                    if mounted {
                        let slot = row.child().item(crate::layout::flex::item().grow()).ui();
                        list_id = Some(slot.id());
                        let mut list = ScrollList::new(&mut state).count(20).begin(slot);
                        while let Some((_, mut item)) = list.next() {
                            item.fit(blit::Fit::exact(Size::new(140.0, 20.0)));
                        }
                    }
                },
            );
            tree.layout(&mut TestContext);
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
}
