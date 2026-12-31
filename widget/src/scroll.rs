use blit::{
    Animation, Axis, Container, Context, Id, Layout, LayoutCx, NodeId, Point, Rect, Scalar, Scope, Ui,
    internal::animator::Animator,
};

use self::shared::*;

blit::builder! {
    /// use for arbitrary content such as forms and small collections
    /// builds all content every frame
    pub struct Scroll<'a, T: Scalar> {
        new(state: &'a mut State<T>),
        axis: Axis = Axis::Vertical,
        #[into]
        animation: Animation = Animation::default(),
        scroll_speed: f32 = 1.0,
        inertia_friction: f32 = 2.5,
        minimum_thumb_extent: T = T::from_f32(1.0),
        /// scrollbars cover the content instead of taking space beside it
        floating: bool = false,
    }
}

impl<T: Scalar> Scroll<'_, T> {
    pub fn begin<C>(self, mut ui: Ui<'_, C>) -> Parts<'_, C>
    where
        C: Context<Scalar = T>,
    {
        let Self {
            state,
            axis,
            animation,
            scroll_speed,
            inertia_friction,
            minimum_thumb_extent,
            floating,
        } = self;
        let parts = ui.scope();
        let content_id = ui.resolve(parts, CONTENT);
        let (thumb_active, viewport_known) = update(state, &mut ui, parts, axis, scroll_speed, inertia_friction);
        if !viewport_known {
            ui.discard_frame();
        }
        // a focus change reveals the focused node wherever it is
        if ui.focus_moved()
            && let Some(focused) = ui.focus_within()
        {
            let content = ui.node(content_id).area();
            if let Some(content) = content
                && let Some(node) = ui.node(focused).area()
            {
                state.scroll_to(reveal_offset(state, axis, content, node));
            }
        }
        match state.request.target {
            Goal::Node(target) => {
                let revealed = ui.node(content_id).area().zip(ui.node(target).area());
                match revealed {
                    Some((content, node)) => {
                        state.request.target = Goal::Offset(reveal_offset(state, axis, content, node));
                        animate(state, &mut ui, animation, viewport_known);
                    }
                    None if core::mem::replace(&mut state.request.missed, true) => state.request = Request::default(),
                    None => ui.discard_frame(),
                }
            }
            _ => animate(state, &mut ui, animation, viewport_known),
        }
        let offset = state.offset;
        let maximum = state.maximum_offset();
        // from the previous layout so the thumb trails content changes by a frame
        let progress = (maximum > T::ZERO).then(|| ThumbProgress {
            position: offset.clamp(T::ZERO, maximum).to_f32() / maximum.to_f32(),
            visible_fraction: state.viewport_extent.to_f32() / state.content_extent.to_f32(),
        });
        ui.clip();
        let viewport = ui.layout(ScrollLayout {
            axis,
            offset,
            viewport_extent: state.viewport_extent,
            floating,
        });
        Parts {
            viewport,
            parts,
            axis,
            minimum: minimum_thumb_extent,
            floating,
            thumb_active,
            progress,
        }
    }
}

#[must_use]
pub struct Parts<'ui, C: Context> {
    viewport: Container<'ui, C, ScrollLayout<C::Scalar>>,
    parts: Scope,
    axis: Axis,
    minimum: C::Scalar,
    floating: bool,
    thumb_active: bool,
    progress: Option<ThumbProgress>,
}

impl<'ui, C: Context> Parts<'ui, C> {
    /// builds the scrollbar while the content overflows the viewport
    pub fn scrollbar(&mut self) -> Option<Bar<'_, C>> {
        let progress = self.progress?;
        let mut track = self
            .viewport
            .child()
            .key(self.parts, TRACK)
            .item(ScrollItem::Track)
            .ui();
        if self.floating {
            track.z_index(1);
        }
        Some(Bar {
            track,
            active: self.thumb_active,
            parts: self.parts,
            place: ThumbPlace {
                axis: self.axis,
                minimum: self.minimum,
                progress,
            },
        })
    }

    pub fn content(self) -> Ui<'ui, C> {
        self.viewport
            .into_child()
            .key(self.parts, CONTENT)
            .item(ScrollItem::Content)
            .ui()
    }
}

#[must_use]
pub struct Bar<'a, C: Context> {
    pub track: Ui<'a, C>,
    pub active: bool,
    pub(crate) parts: Scope,
    pub(crate) place: ThumbPlace<C::Scalar>,
}

impl<'a, C: Context> Bar<'a, C> {
    pub fn thumb(self) -> Ui<'a, C> {
        let track = self.track.id();
        self.track
            .layout(())
            .into_child()
            .key(self.parts, THUMB)
            .place(track, self.place)
    }
}

/// persistent scroll position and motion
#[derive(Debug, Default)]
pub struct State<T> {
    /// scroll position which may temporarily be outside the scrollable range after a request
    pub offset: T,
    pub content_extent: T,
    pub viewport_extent: T,
    inertia: Inertia,
    request: Request<T>,
}

impl<T: Scalar> State<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn maximum_offset(&self) -> T {
        (self.content_extent - self.viewport_extent).max(T::ZERO)
    }

    pub fn scroll_by(&mut self, amount: T) {
        self.scroll_to(self.offset.endpoint(amount));
    }

    /// queues an offset resolved against the scroll area's measured limits
    /// retargeting carries existing request velocity
    pub fn scroll_to(&mut self, offset: T) {
        self.inertia.stop();
        self.request.target = Goal::Offset(offset);
    }

    /// queues a node of the scroll content to reveal within the viewport
    pub fn reveal(&mut self, target: Id) {
        self.inertia.stop();
        self.request.target = Goal::Node(target);
        self.request.missed = false;
    }

    /// sets the offset immediately without animation
    pub fn jump_to(&mut self, offset: T) {
        self.stop();
        self.offset = offset;
    }

    pub fn stop(&mut self) {
        self.inertia.stop();
        self.request = Request::default();
    }

    pub fn is_moving(&self) -> bool {
        match self.request.target {
            Goal::None => self.inertia.velocity != 0.0,
            Goal::Offset(_) | Goal::Node(_) => true,
        }
    }
}

#[derive(Debug, Default)]
struct Request<T> {
    target: Goal<T>,
    animator: Option<Animator<T, 1>>,
    // the node target was missing from the previous build, which may have added it
    missed: bool,
}

#[derive(Clone, Copy, Debug, Default)]
enum Goal<T> {
    #[default]
    None,
    Offset(T),
    Node(Id),
}

#[derive(Clone, Copy)]
struct ScrollLayout<T> {
    axis: Axis,
    offset: T,
    viewport_extent: T,
    floating: bool,
}

#[derive(Clone, Copy, Default)]
enum ScrollItem {
    #[default]
    Content,
    Track,
}

impl<C: Context<Scalar = T>, T: Scalar> Layout<C> for ScrollLayout<T> {
    type Item = ScrollItem;

    fn fit(&self, ui: &mut LayoutCx<'_, C, Self::Item>, axis: Axis) -> blit::Fit<T> {
        let (Some(content), track) = scroll_parts(ui) else {
            return blit::Fit::ZERO;
        };
        let mut extent = ui.fit(content, axis);
        if axis == self.axis {
            extent.min = T::ZERO;
        } else if !self.floating
            && let Some(track) = track
        {
            let track_fit = ui.fit(track, axis);
            extent.min = extent.min.endpoint(track_fit.min);
            extent.natural = extent.natural.endpoint(track_fit.natural);
        }
        extent
    }

    fn distribute(&self, ui: &mut LayoutCx<'_, C, Self::Item>, axis: Axis, extent: T) {
        let (Some(content), track) = scroll_parts(ui) else {
            return;
        };
        if axis == self.axis {
            let content_extent = ui.set_extent(content, ui.fit(content, axis).natural);
            let maximum = (content_extent - extent).max(T::ZERO);
            let offset = self.offset.clamp(T::ZERO, maximum);
            if extent != self.viewport_extent || offset != self.offset {
                ui.request_frame();
            }
            ui.set_offset(content, -offset);
            if let Some(track) = track {
                if maximum > T::ZERO {
                    ui.set_extent(track, extent);
                    ui.set_offset(track, T::ZERO);
                } else {
                    // move past the clipped viewport so non-zero min constraints stay hidden
                    ui.set_extent(track, T::ZERO);
                    ui.set_offset(track, extent);
                }
            }
        } else {
            let thickness = track.map_or(T::ZERO, |track| ui.fit(track, axis).natural.min(extent));
            let gutter = if self.floating { T::ZERO } else { thickness };
            ui.set_extent(content, (extent - gutter).max(T::ZERO));
            ui.set_offset(content, T::ZERO);
            if let Some(track) = track {
                let thickness = ui.set_extent(track, thickness);
                ui.set_offset(track, extent - thickness);
            }
        }
    }
}

fn scroll_parts<C: Context>(ui: &LayoutCx<'_, C, ScrollItem>) -> (Option<NodeId>, Option<NodeId>) {
    let (mut content, mut track) = (None, None);
    for child in ui.children() {
        match *ui.item(child) {
            ScrollItem::Content => content = Some(child),
            ScrollItem::Track => track = Some(child),
        }
    }
    (content, track)
}

/// updates scroll input and motion returning thumb activity and viewport availability
/// uses the content and thumb children for geometry when present
fn update<C: Context>(
    state: &mut State<C::Scalar>,
    ui: &mut Ui<'_, C>,
    parts: Scope,
    axis: Axis,
    scroll_speed: f32,
    inertia_friction: f32,
) -> (bool, bool) {
    let viewport_known = if let Some(area) = ui.area() {
        state.viewport_extent = axis.extent(area.size());
        true
    } else {
        false
    };
    let content_id = ui.resolve(parts, CONTENT);
    if let Some(area) = ui.node(content_id).area() {
        state.content_extent = axis.extent(area.size());
    }

    let motion = content_input(ui, axis, !state.inertia.tracking && state.inertia.velocity != 0.0);
    if motion.active || motion.deactivated || motion.delta != Point::ZERO {
        state.request = Request::default();
    }
    let maximum = state.maximum_offset();
    let (thumb_active, scrollbar) = scrollbar_input(&mut state.inertia, ui, parts, axis, state.viewport_extent);
    if let Some(action) = scrollbar {
        state.request = Request::default();
        match action {
            ScrollbarInput::Thumb(delta) => move_by(state, delta * maximum.to_f32()),
            ScrollbarInput::Track(position) => {
                state.offset = C::Scalar::from_f32(position * maximum.to_f32()).clamp(C::Scalar::ZERO, maximum);
                state.inertia.remainder = 0.0;
            }
            ScrollbarInput::Idle => {}
        }
    } else {
        let delta = content_motion(&mut state.inertia, ui, axis, scroll_speed, inertia_friction, motion);
        move_by(state, delta);
    }
    (thumb_active, viewport_known)
}

fn animate<C: Context>(state: &mut State<C::Scalar>, ui: &mut Ui<'_, C>, animation: Animation, viewport_known: bool) {
    let request = &mut state.request;
    let target = match request.target {
        // the widget that holds the content turns a node goal into an offset first
        Goal::None | Goal::Node(_) => return,
        _ if !viewport_known => return,
        Goal::Offset(offset) => offset,
    };
    request.target = Goal::Offset(target);
    // bounds here describe the previous frame, so clamping a destination now would
    // stop at the old end when content is appended and scrolled to in the same frame
    // bound the moving position, then pass the original destination to layout when motion ends
    // layout clamps it to the new content size and the next update clamps state.offset
    let maximum = (state.content_extent - state.viewport_extent).max(C::Scalar::ZERO);
    let goal = if target.is_finite() {
        target
    } else {
        target.clamp(C::Scalar::ZERO, maximum)
    };
    let animator = request
        .animator
        .get_or_insert_with(|| Animator::new([state.offset], Animation::default()));
    animator.advance([goal], [true], animation, ui.time());
    let offset = animator.clamp(0, C::Scalar::ZERO, maximum, ui.time());
    if animator.is_active() {
        state.offset = offset;
        ui.request_frame();
    } else {
        state.offset = target;
        *request = Request::default();
    }
}

fn move_by<T: Scalar>(state: &mut State<T>, amount: f32) {
    let maximum = state.maximum_offset();
    let whole = state.inertia.pixel_delta(amount);
    let offset = state.offset.endpoint(whole);
    state.offset = offset.clamp(T::ZERO, maximum);
    if state.offset != offset
        || (state.offset == T::ZERO && state.inertia.remainder < 0.0)
        || (state.offset == maximum && state.inertia.remainder > 0.0)
    {
        state.inertia.remainder = 0.0;
        state.inertia.velocity = 0.0;
    }
}

/// the offset that moves the least to bring `node` into view, from previous layout areas
fn reveal_offset<T: Scalar>(state: &State<T>, axis: Axis, content: Rect<T>, node: Rect<T>) -> T {
    let start = match axis {
        Axis::Horizontal => node.x - content.x,
        Axis::Vertical => node.y - content.y,
    };
    let end = start.endpoint(axis.extent(node.size()));
    state.offset.clamp((end - state.viewport_extent).min(start), start)
}

const CONTENT: u8 = 0;
#[cfg(test)]
mod tests {
    use core::time::Duration;
    use std::cell::Cell;

    use blit::{Fit, Size, Slop, Spring, Tree, input::Input};

    use super::*;
    use crate::interact;

    #[test]
    fn release_preserves_recent_velocity() {
        for gap in [0, 16, 33, 100, 500] {
            let mut tree = Tree::new(Size::uniform(200.0));
            let mut inertia = Inertia {
                velocity: 1000.0,
                tracking: true,
                last_frame: Some(Duration::from_millis(64)),
                sample_time: Some(Duration::from_millis(64)),
                ..Inertia::default()
            };
            tree.build(
                &mut (),
                Duration::from_millis(64 + gap),
                Input::None,
                |mut ui: Ui<'_, ()>| {
                    content_motion(
                        &mut inertia,
                        &mut ui,
                        Axis::Vertical,
                        1.0,
                        2.5,
                        interact::scroll::Response {
                            continuous: true,
                            released: true,
                            deactivated: true,
                            ..Default::default()
                        },
                    );
                },
            );
            assert_eq!(inertia.velocity, if gap < 100 { 1000.0 } else { 0.0 });
        }
    }

    #[test]
    fn touch_motion_stops_and_survives_batched_release() {
        use blit::input::TouchPhase;

        for held in [false, true] {
            let mut tree = Tree::new(Size::uniform(200.0));
            tree.set_slop(Slop::new().touch(6.0).mouse(2.0));
            let mut state = State::<f32>::new();
            let mut step = |millis, phase: Option<TouchPhase>, y| {
                tree.build(
                    &mut (),
                    Duration::from_millis(millis),
                    phase.map_or(Input::None, |phase| Input::Touch {
                        id: 1,
                        position: Point::new(50.0, y),
                        phase,
                    }),
                    |ui: Ui<'_, ()>| {
                        let mut scroll = Scroll::new(&mut state).begin(ui);
                        if let Some(bar) = scroll.scrollbar() {
                            bar.thumb();
                        }
                        scroll.content().fit(Fit::exact(Size::new(200.0, 4000.0)));
                    },
                );
                tree.layout(&mut ());
                (state.offset, state.is_moving())
            };
            step(0, None, 0.0);
            step(16, None, 0.0);
            step(32, Some(TouchPhase::Down), 180.0);
            let (offset, _) = step(48, Some(TouchPhase::Move), 150.0);
            assert!((offset - 24.0).abs() < 0.001);
            if held {
                assert!(!step(500, Some(TouchPhase::Up), 150.0).1);
                assert_eq!(step(516, None, 0.0).0, offset);
            } else {
                assert!(step(48, Some(TouchPhase::Up), 130.0).1);
                let (coasting, _) = step(64, None, 0.0);
                assert!(coasting > offset + 20.0);
                assert_eq!(step(80, Some(TouchPhase::Down), 100.0), (coasting, false));
                assert_eq!(step(96, None, 0.0), (coasting, false));
            }
        }
    }

    #[test]
    fn scrollbars_appear_on_overflow_and_floating_ones_leave_the_content_width() {
        for (floating, height, width) in [(false, 400.0, 199.0), (true, 400.0, 200.0), (false, 100.0, 200.0)] {
            let mut tree = crate::test::tree();
            let mut state = State::<f32>::new();
            let mut step = || {
                crate::test::step(&mut tree, Input::None, |ui: Ui<'_, ()>| {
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
            step();
            step();
            let (area, bar) = step();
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
        let mut tree = crate::test::tree();
        let mut state = State::<f32>::new();
        let focused = Cell::new(None);
        let target = Cell::new(None);
        let mut step = |state: &mut State<f32>| {
            for _ in 0..3 {
                crate::test::step(&mut tree, Input::None, |ui: Ui<'_, ()>| {
                    let mut scroll = Scroll::new(state).begin(ui);
                    if let Some(bar) = scroll.scrollbar() {
                        bar.thumb();
                    }
                    let mut rows = scroll.content().layout(crate::layout::flex::column());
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
        step(&mut state);
        state.reveal(target.get().unwrap());
        assert_eq!(step(&mut state), 600.0);
        assert!(!state.is_moving());
        // a focus change reveals once, so scrolling away from a row that stays focused sticks
        state.scroll_to(0.0);
        step(&mut state);
        focused.set(Some(17));
        assert_eq!(step(&mut state), 600.0);
        state.scroll_to(0.0);
        assert_eq!(step(&mut state), 0.0);
    }

    #[test]
    fn animated_requests_retarget_bound_and_settle() {
        let mut tree = Tree::new(Size::uniform(100.0));
        let mut state = State {
            content_extent: 1000.0,
            viewport_extent: 100.0,
            ..State::default()
        };
        let spring = Spring::new(0.500, 0.3).rest_distance(0.01).rest_speed(0.01);
        let mut step = |state: &mut State<f32>, animation: Animation, millis| {
            tree.build(
                &mut (),
                Duration::from_millis(millis),
                Input::None,
                |mut ui: Ui<'_, ()>| animate(state, &mut ui, animation, true),
            );
            tree.layout(&mut ());
        };
        state.scroll_to(500.0);
        step(&mut state, spring.into(), 0);
        step(&mut state, spring.into(), 30);
        let moving = state.offset;
        assert!(moving > 0.0 && moving < 500.0);
        state.scroll_to(0.0);
        step(&mut state, spring.into(), 30);
        assert_eq!(state.offset, moving);
        step(&mut state, spring.into(), 31);
        assert!(state.offset > moving);
        state.scroll_to(10_000.0);
        step(&mut state, spring.into(), 31);
        step(&mut state, spring.into(), 2000);
        move_by(&mut state, 0.0);
        assert_eq!(state.offset, 900.0);
        assert!(!state.is_moving());
        assert!(state.request.animator.is_none());
        state.scroll_to(300.0);
        step(&mut state, Animation::default(), 2000);
        assert_eq!(state.offset, 300.0);
        assert_eq!(tree.next_wake(), None);
    }
}

pub(crate) mod shared {
    use core::time::Duration;

    use blit::{Axis, Constraints, Context, Place, PlaceCx, Point, Rect, Scalar, Scope, Ui};

    use crate::interact;

    pub const TRACK: u8 = 1;
    pub const THUMB: u8 = 2;

    #[derive(Clone, Copy)]
    pub struct ThumbPlace<T> {
        pub axis: Axis,
        pub minimum: T,
        pub progress: ThumbProgress,
    }

    impl<C: Context<Scalar = T>, T: Scalar> Place<C> for ThumbPlace<T> {
        fn place(&self, cx: &mut PlaceCx<'_, C>, track: Rect<T>) -> Point<T> {
            let (viewport, progress) = (self.axis.extent(track.size()), self.progress);
            let mut size = track.size();
            let extent = T::from_f32(viewport.to_f32() * progress.visible_fraction)
                .max(self.minimum.max(T::ZERO))
                .min(viewport);
            self.axis.set_extent(&mut size, extent);
            let extent = self.axis.extent(cx.layout(Constraints::tight(size)));
            let offset = T::from_f32(progress.position * (viewport - extent).max(T::ZERO).to_f32());
            match self.axis {
                Axis::Vertical => Point::new(track.x, track.y + offset),
                Axis::Horizontal => Point::new(track.x + offset, track.y),
            }
        }
    }

    #[derive(Clone, Copy)]
    pub struct ThumbProgress {
        pub position: f32,
        pub visible_fraction: f32,
    }

    #[derive(Debug, Default)]
    pub struct Inertia {
        pub velocity: f32,
        pub tracking: bool,
        pub last_frame: Option<Duration>,
        pub remainder: f32,
        pub sample_time: Option<Duration>,
        pub pending_delta: f32,
    }

    impl Inertia {
        pub fn stop(&mut self) {
            self.remainder = 0.0;
            self.velocity = 0.0;
            self.tracking = false;
            self.sample_time = None;
            self.pending_delta = 0.0;
        }

        pub fn pixel_delta<T: Scalar>(&mut self, amount: f32) -> T {
            let delta = amount + self.remainder;
            let whole = if amount == 0.0 { T::ZERO } else { T::from_f32(delta) };
            self.remainder = delta - whole.to_f32();
            whole
        }
    }

    pub enum ScrollbarInput {
        Thumb(f32),
        Track(f32),
        Idle,
    }

    pub fn scrollbar_input<C: Context>(
        state: &mut Inertia,
        ui: &mut Ui<'_, C>,
        scroll: Scope,
        axis: Axis,
        viewport_extent: C::Scalar,
    ) -> (bool, Option<ScrollbarInput>) {
        let thumb_id = ui.resolve(scroll, THUMB);
        let track_id = ui.resolve(scroll, TRACK);
        let drag = interact::drag().on_press(true);
        let (thumb_area, thumb) = {
            let mut part = ui.node(thumb_id);
            (part.area(), part.interact(drag))
        };
        let (track_area, track) = {
            let mut part = ui.node(track_id);
            (part.area(), part.interact(drag))
        };
        let active = thumb.active || track.active;
        // cancelled drags leave the offset alone
        let thumb_moved = thumb.active || thumb.released;
        let track_delta = match axis {
            Axis::Horizontal => track.delta.x,
            Axis::Vertical => track.delta.y,
        };
        let track_moved = track.active || track.released && track_delta != C::Scalar::ZERO;
        if !thumb_moved && !track_moved {
            return (active, None);
        }
        state.last_frame = Some(ui.time());
        let extent = thumb_area.map_or(C::Scalar::ZERO, |area| axis.extent(area.size()));
        let travel = viewport_extent - extent;
        state.velocity = 0.0;
        state.tracking = false;
        if travel <= C::Scalar::ZERO {
            return (active, Some(ScrollbarInput::Idle));
        }
        let travel = travel.to_f32();
        let action = if thumb_moved {
            let delta = match axis {
                Axis::Horizontal => thumb.delta.x,
                Axis::Vertical => thumb.delta.y,
            };
            ScrollbarInput::Thumb(delta.to_f32() / travel)
        } else if let Some(area) = track_area {
            let position = match axis {
                Axis::Horizontal => track.position.x - area.x,
                Axis::Vertical => track.position.y - area.y,
            };
            ScrollbarInput::Track(((position.to_f32() - extent.to_f32() / 2.0) / travel).clamp(0.0, 1.0))
        } else {
            ScrollbarInput::Idle
        };
        (active, Some(action))
    }

    /// wheel scrolling and touch panning over the content
    pub fn content_input<C: Context>(ui: &mut Ui<'_, C>, axis: Axis, coasting: bool) -> interact::scroll::Response {
        let scroll = ui.interact(interact::scroll().axis(axis));
        let pan = ui.interact(
            interact::drag()
                .axis(axis)
                .trigger(interact::Trigger::TOUCH)
                .on_press(coasting),
        );
        if !pan.active && !pan.deactivated {
            return scroll;
        }
        // touches pan the content, moving it against the finger
        let mut delta = Point::new(-pan.delta.x.to_f32(), -pan.delta.y.to_f32());
        if pan.activated {
            let distance = libm::hypotf(delta.x, delta.y);
            if distance > 0.0 {
                let scale = (1.0 - ui.slop().touch.to_f32() / distance).max(0.0);
                delta.x *= scale;
                delta.y *= scale;
            }
        }
        interact::scroll::Response {
            active: pan.active,
            activated: pan.activated,
            deactivated: pan.deactivated,
            released: pan.released,
            delta,
            continuous: true,
        }
    }

    pub fn content_motion<C: Context>(
        state: &mut Inertia,
        ui: &mut Ui<'_, C>,
        axis: Axis,
        scroll_speed: f32,
        inertia_friction: f32,
        motion: interact::scroll::Response,
    ) -> f32 {
        let now = ui.time();
        let previous = state.last_frame.replace(now);
        let elapsed = previous.map_or(0.0, |previous| now.saturating_sub(previous).as_secs_f32());
        let moving = motion.active || motion.deactivated || motion.delta != Point::ZERO;
        let delta = match axis {
            Axis::Horizontal => motion.delta.x,
            Axis::Vertical => motion.delta.y,
        };
        let mut direct_delta = delta * scroll_speed;
        if motion.continuous {
            if motion.activated || motion.deactivated && !motion.released {
                state.velocity = 0.0;
                state.pending_delta = 0.0;
                state.remainder = 0.0;
            }
            if motion.activated {
                state.sample_time = if delta == 0.0 { Some(now) } else { previous };
            }
            state.tracking = motion.active;
        } else if moving {
            state.velocity = 0.0;
            state.tracking = false;
        }

        if motion.continuous && (motion.active || motion.released) {
            let sample_time = state.sample_time.get_or_insert(previous.unwrap_or(now));
            let sample_elapsed = now.saturating_sub(*sample_time).as_secs_f32();
            if delta != 0.0 {
                state.pending_delta += delta * scroll_speed;
                if sample_elapsed > 0.0 {
                    let velocity =
                        (state.pending_delta / sample_elapsed).clamp(-MAX_SCROLL_VELOCITY, MAX_SCROLL_VELOCITY);
                    state.velocity = if state.velocity == 0.0 {
                        velocity
                    } else {
                        (state.velocity + velocity) * 0.5
                    };
                    state.pending_delta = 0.0;
                    *sample_time = now;
                }
            } else if sample_elapsed >= 0.1 {
                state.velocity = 0.0;
            }
        }

        if !state.tracking && state.velocity != 0.0 {
            let elapsed = if moving { 0.0 } else { elapsed };
            let decay = libm::expf(-inertia_friction * elapsed);
            let delta = state.velocity * (1.0 - decay) / inertia_friction;
            state.velocity *= decay;
            direct_delta += delta;
            if state.velocity.abs() < MIN_SCROLL_VELOCITY {
                state.velocity = 0.0;
            } else {
                ui.request_frame();
            }
        }
        direct_delta
    }

    const MIN_SCROLL_VELOCITY: f32 = 5.0;
    const MAX_SCROLL_VELOCITY: f32 = 12_000.0;
}
