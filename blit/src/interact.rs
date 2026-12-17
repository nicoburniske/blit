use crate::*;

/// stateful input handler attached to a node with [`Ui::interact`]
///
/// state is kept per node and type while the node keeps calling [`Ui::interact`]
///
/// across input types, `claim` reserves input for this update only, while `capture` holds
/// ownership across frames until the sequence ends
///
/// # contacts
///
/// a [`Contact`] is one mouse button press or touch, supporting one mouse and any number of
/// simultaneous touches
///
/// each frame runs two passes in postorder (children before parents, same node in registration
/// order):
///
/// 1. [`Self::capture`] takes pending contacts with [`CaptureCx::capture`], e.g. a drag past
///    slop. captured contacts stay [`Contact::owned`] until they end or the node disappears
/// 2. [`Self::update`] returns the response. [`InteractCx::claim`] claims a pending contact
///    for this frame so ancestors leave it alone, e.g. a click
///
/// # scroll
///
/// - **scroll** ([`InteractCx::scroll`]): follows the pointer and stays with a node after
///   [`InteractCx::capture_scroll`]
///
/// ```
/// use core::time::Duration;
/// use blit::{CaptureCx, Context, Interact, InteractCx, Phase};
///
/// #[derive(Clone, Copy)]
/// struct LongPress(Duration);
///
/// impl<C: Context> Interact<C> for LongPress {
///     type State = ();
///     type Response = bool;
///
///     fn capture(&self, _: &(), cx: &mut CaptureCx<'_, C::Scalar>) {
///         // already holding a captured contact
///         if cx.contacts().any(|contact| contact.owned) {
///             return;
///         }
///         for contact in cx.contacts() {
///             if matches!(contact.phase, Phase::Ended | Phase::Cancelled) {
///                 continue;
///             }
///             let due = contact.started + self.0;
///             if cx.time() >= due {
///                 cx.capture(contact.id);
///                 return;
///             }
///             cx.wake_at(due);
///         }
///     }
///
///     fn update(&self, _: &mut (), cx: &mut InteractCx<'_, C::Scalar>) -> bool {
///         cx.contacts().any(|contact| {
///             contact.owned && !matches!(contact.phase, Phase::Ended | Phase::Cancelled)
///         })
///     }
/// }
/// ```
pub trait Interact<C: Context>: Copy + 'static {
    /// state kept between updates
    type State: Copy + Default + 'static;
    /// returned from [`Ui::interact`]
    type Response: Copy + 'static;

    /// captures pending contacts before any interaction updates
    fn capture(&self, _state: &Self::State, _cx: &mut CaptureCx<'_, C::Scalar>) {}

    /// the first call has no input or contacts
    fn update(&self, state: &mut Self::State, cx: &mut InteractCx<'_, C::Scalar>) -> Self::Response;
}

crate::builder! {
    /// movement in frame coordinates before a press becomes a drag
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Slop<T: Default> {
        new(),
        touch: T = T::default(),
        mouse: T = T::default(),
    }
}

impl<T: Copy> Slop<T> {
    pub const fn uniform(value: T) -> Self {
        Self {
            touch: value,
            mouse: value,
        }
    }
}

/// identifies one press or touch within a [`Tree`]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ContactId(NonZeroU32);

/// kind of pointer producing a contact
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContactSource {
    Mouse(MouseButton),
    Touch(u64),
}

/// keyboard and text input routed through [`Ui::keyboard`]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyboardEvent<'a> {
    Key(KeyInput),
    Text(&'a str),
}

/// routing tier for [`Ui::keyboard`]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyRoute {
    /// only when this node itself is focused
    Focused,
    /// focused node and its ancestors up to the nearest moved ancestor, child before parent
    Bubble,
    /// fallback when nothing else matched
    Global,
}

/// wheel or trackpad input for this node
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollEvent {
    pub phase: Phase,
    pub delta: Point<f32>,
    /// trackpad gesture rather than discrete wheel steps
    pub continuous: bool,
}

/// lifecycle stage of a contact or scroll sequence
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    /// no new input for this contact
    Held = 0,
    Started = 1,
    Changed = 2,
    Ended = 3,
    /// cancels the gesture without treating it as a release
    Cancelled = 4,
}

/// input and timing for [`Interact::update`]
pub struct InteractCx<'a, T> {
    owner: Owner,
    node: u32,
    end: u32,
    contacts: &'a [TrackedContact<T>],
    scroll: &'a mut Option<TrackedScroll>,
    focused: &'a mut Option<Id>,
    focus_taken: &'a mut bool,
    hover: Option<HitTarget>,
    deadline: &'a mut Option<Duration>,
    input: &'a Input<T>,
    time: Duration,
    slop: Slop<T>,
}

impl<'a, T: Scalar> InteractCx<'a, T> {
    /// the current frame time
    pub fn time(&self) -> Duration {
        self.time
    }

    /// drag thresholds configured on the [`Tree`]
    pub fn slop(&self) -> Slop<T> {
        self.slop
    }

    /// schedules another update at `time` even without new input
    pub fn wake_at(&mut self, time: Duration) {
        *self.deadline = Some(self.deadline.map_or(time, |deadline| deadline.min(time)));
    }

    /// live mouse presses and touches available to this interaction
    pub fn contacts(&self) -> Contacts<'a, T> {
        Contacts {
            contacts: self.contacts.iter(),
            owner: self.owner,
            node: self.node,
            end: self.end,
        }
    }

    /// claims a pending contact for this update
    ///
    /// returns `false` if the contact is missing, does not reach this node, is already claimed
    /// by another node, or is captured
    pub fn claim(&mut self, id: ContactId) -> bool {
        let Some(tracked) = self.contacts.iter().find(|tracked| tracked.id == id) else {
            return false;
        };
        if let Route::Pending {
            target: Some(target),
            claim,
        } = tracked.route.get()
            && target.reaches(self.node, self.end)
            && claim.is_none_or(|claim| claim == self.owner.id)
        {
            tracked.route.set(Route::Pending {
                target: Some(target),
                claim: Some(self.owner.id),
            });
            return true;
        }
        false
    }

    pub fn hovered(&self) -> bool {
        self.hover.is_some_and(|hover| hover.reaches(self.node, self.end))
    }

    pub fn focused(&self) -> bool {
        *self.focused == Some(self.owner.id)
    }

    /// focuses this node unless a deeper node took focus during this update
    pub fn focus(&mut self) {
        if !*self.focus_taken {
            *self.focused = Some(self.owner.id);
            *self.focus_taken = true;
        }
    }

    /// this frame's input regardless of focus or claims
    pub fn input(&self) -> &'a Input<T> {
        self.input
    }

    /// scrolling over this node, or the cancellation of a sequence it held
    pub fn scroll(&self) -> Option<ScrollEvent> {
        let scroll = (*self.scroll)?;
        let event = scroll.event.filter(|_| match scroll.owner {
            Some(owner) => owner == self.owner,
            None => scroll.target.is_some_and(|target| target.reaches(self.node, self.end)),
        });
        event.or((scroll.cancelled == Some(self.owner)).then_some(ScrollEvent {
            phase: Phase::Cancelled,
            delta: Point::ZERO,
            continuous: true,
        }))
    }

    /// captures a continuous scroll sequence over this node until it ends
    pub fn capture_scroll(&mut self) {
        let owner = self.owner;
        let (node, end) = (self.node, self.end);
        if let Some(scroll) = self.scroll
            && scroll.owner.is_none()
            && scroll.target.is_some_and(|target| target.reaches(node, end))
        {
            scroll.owner = Some(owner);
        }
    }
}

/// input and timing for [`Interact::capture`]
pub struct CaptureCx<'a, T> {
    owner: Owner,
    node: u32,
    end: u32,
    contacts: &'a [TrackedContact<T>],
    deadline: &'a mut Option<Duration>,
    time: Duration,
    slop: Slop<T>,
}

impl<'a, T: Scalar> CaptureCx<'a, T> {
    /// the current frame time
    pub fn time(&self) -> Duration {
        self.time
    }

    /// drag thresholds configured on the [`Tree`]
    pub fn slop(&self) -> Slop<T> {
        self.slop
    }

    /// schedules another update at `time` even without new input
    pub fn wake_at(&mut self, time: Duration) {
        *self.deadline = Some(self.deadline.map_or(time, |deadline| deadline.min(time)));
    }

    /// pending contacts reaching this node and contacts captured by this interaction
    pub fn contacts(&self) -> Contacts<'a, T> {
        Contacts {
            contacts: self.contacts.iter(),
            owner: self.owner,
            node: self.node,
            end: self.end,
        }
    }

    /// captures a contact until it ends or this node disappears
    ///
    /// returns `false` if the contact is missing, does not reach this node, or is captured by
    /// another interaction
    pub fn capture(&mut self, id: ContactId) -> bool {
        let Some(tracked) = self.contacts.iter().find(|tracked| tracked.id == id) else {
            return false;
        };
        match tracked.route.get() {
            Route::Captured { owner } if owner == self.owner => true,
            Route::Pending {
                target: Some(target), ..
            } if target.reaches(self.node, self.end) => {
                tracked.route.set(Route::Captured { owner: self.owner });
                true
            }
            _ => false,
        }
    }
}

/// a mouse button press or touch, from down to release or cancellation
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact<T> {
    pub id: ContactId,
    pub source: ContactSource,
    pub phase: Phase,
    pub origin: Point<T>,
    pub position: Point<T>,
    /// movement since the previous input
    pub delta: Point<T>,
    /// when the press started
    pub started: Duration,
    /// the position hits this node or one of its children
    pub over: bool,
    /// captured by this interaction
    pub owned: bool,
}

/// contacts yielded by [`InteractCx::contacts`] and [`CaptureCx::contacts`]
pub struct Contacts<'a, T> {
    contacts: core::slice::Iter<'a, TrackedContact<T>>,
    owner: Owner,
    node: u32,
    end: u32,
}

impl<'a, T: Scalar> Iterator for Contacts<'a, T> {
    type Item = Contact<T>;

    fn next(&mut self) -> Option<Self::Item> {
        for tracked in self.contacts.by_ref() {
            let owned = match tracked.route.get() {
                Route::Captured { owner } if owner == self.owner => true,
                Route::Pending {
                    target: Some(target),
                    claim,
                } if target.reaches(self.node, self.end) && claim.is_none_or(|claim| claim == self.owner.id) => false,
                _ => continue,
            };
            return Some(Contact {
                id: tracked.id,
                source: tracked.source,
                phase: tracked.phase,
                origin: tracked.origin,
                position: tracked.position,
                delta: tracked.delta,
                started: tracked.started,
                over: tracked.hit.is_some_and(|hit| hit.reaches(self.node, self.end)),
                owned,
            });
        }
        None
    }
}

//
// internals
//

// slot node for a named widget missing from the layout
const UNRESOLVED: u32 = u32::MAX;

#[derive(Default)]
pub struct InteractionState<T> {
    pub clips: Vec<ResolvedClip<T>>,
    pub deadline: Option<Duration>,
    pub focused: Option<Id>,
    // focus as the latest build saw it
    pub focus_seen: Option<Id>,
    pub mouse_position: Option<Point<T>>,
    pub slop: Slop<T>,
    contacts: Vec<TrackedContact<T>>,
    next_contact: u32,
    scroll: Option<TrackedScroll>,
    hits: Vec<HitItem<T>>,
    kinds: Kinds<T>,
    keys: KeyRouter,
}

impl<T: Scalar> InteractionState<T> {
    pub fn interact<C: Context<Scalar = T>, K: Interact<C>>(
        &mut self,
        id: Id,
        config: K,
        time: Duration,
    ) -> K::Response {
        fn update<T: Scalar, C: Context<Scalar = T>, K: Interact<C>>(
            kinds: &mut Kinds<T>,
            index: usize,
            cx: &mut InteractCx<'_, T>,
        ) {
            let (config, state, response) = kinds.get_mut::<C, K>(index);
            *response = config.update(state, cx);
        }

        fn capture<T: Scalar, C: Context<Scalar = T>, K: Interact<C>>(
            kinds: &Kinds<T>,
            index: usize,
            cx: &mut CaptureCx<'_, T>,
        ) {
            let (config, state, _) = kinds.get::<C, K>(index);
            config.capture(state, cx);
        }

        fn copy<T: Scalar, C: Context<Scalar = T>, K: Interact<C>>(src: &Bump, offset: u32, dst: &mut Bump) -> u32 {
            // safety: offset identifies a live value of this kind
            let value = unsafe { *src.get::<(K, K::State, K::Response)>(Offset::new(offset)) };
            dst.push(value).byte()
        }

        let kind = self.kinds.register(
            TypeId::of::<K>(),
            update::<T, C, K>,
            capture::<T, C, K>,
            copy::<T, C, K>,
        );
        match self.kinds.find(id, Some(kind)) {
            Ok(index) => {
                let slot = &mut self.kinds.slots[index];
                if slot.order == UNRESOLVED {
                    slot.order = self.kinds.requested;
                    self.kinds.requested += 1;
                }
                let cell = self.kinds.get_mut::<C, K>(index);
                cell.0 = config;
                cell.2
            }
            Err(bucket) => {
                let mut focused = self.focused;
                let mut state = K::State::default();
                let response = config.update(
                    &mut state,
                    &mut InteractCx {
                        owner: Owner { id, kind },
                        node: UNRESOLVED,
                        end: 0,
                        contacts: &[],
                        scroll: &mut None,
                        focused: &mut focused,
                        focus_taken: &mut true,
                        hover: None,
                        deadline: &mut self.deadline,
                        input: &Input::None,
                        time,
                        slop: self.slop,
                    },
                );
                let offset = self.kinds.state.push((config, state, response)).byte();
                self.kinds.insert_requested(bucket, id, kind, offset);
                response
            }
        }
    }

    pub fn keyboard<'a, F: Fn(KeyboardEvent<'_>) -> bool + Copy + 'static>(
        &mut self,
        id: Id,
        location: &'static Location<'static>,
        route: KeyRoute,
        matcher: F,
        input: &'a Input<T>,
    ) -> Option<KeyboardEvent<'a>> {
        fn check<F: Fn(KeyboardEvent<'_>) -> bool + Copy + 'static>(
            matchers: &Bump,
            offset: u32,
            event: KeyboardEvent<'_>,
        ) -> bool {
            // safety: offset identifies a live matcher pushed into this bump
            let matcher = unsafe { matchers.get::<F>(Offset::new(offset)) };
            matcher(event)
        }

        let mut call = Call::new(id, location);
        for slot in &self.keys.slots {
            if slot.call == call {
                call.repeat += 1;
            }
        }
        let offset = self.keys.matchers.push(matcher).byte();
        self.keys.slots.push(KeySlot {
            call,
            route,
            check: check::<F>,
            offset,
        });
        if self.keys.winner != Some(call) {
            return None;
        }
        keyboard_event(input)
    }

    pub fn begin(&mut self, input: &Input<T>, time: Duration, nodes: &[StoredNode], slots: &Slots) {
        self.contacts
            .retain(|tracked| !matches!(tracked.phase, Phase::Ended | Phase::Cancelled));
        for tracked in &mut self.contacts {
            tracked.phase = Phase::Held;
            tracked.delta = Point::ZERO;
            // claims last one update, claimants renew them
            if let Route::Pending { claim, .. } = tracked.route.get_mut() {
                *claim = None;
            }
        }
        if let Some(scroll) = &mut self.scroll {
            if scroll.active || scroll.cancelled.is_some() {
                scroll.event = None;
            } else {
                self.scroll = None;
            }
        }
        match input {
            Input::MouseDown { position, .. } | Input::MouseMove { position, .. } | Input::MouseUp { position, .. } => {
                let position = *position;
                self.mouse_position = Some(position);
                for index in 0..self.contacts.len() {
                    let ContactSource::Mouse(button) = self.contacts[index].source else {
                        continue;
                    };
                    let released = matches!(input, Input::MouseUp { button: released, .. } if *released == button);
                    self.update(index, position, if released { Phase::Ended } else { Phase::Changed });
                }
                if let Input::MouseDown { button, .. } = input {
                    self.press(ContactSource::Mouse(*button), position, time, nodes);
                }
                if matches!(input, Input::MouseUp { leave: true, .. }) {
                    self.mouse_position = None;
                }
            }
            &Input::Touch {
                id,
                position,
                phase: TouchPhase::Down,
            } => {
                self.press(ContactSource::Touch(id), position, time, nodes);
            }
            &Input::Touch { id, position, phase } => {
                if let Some(index) = self
                    .contacts
                    .iter()
                    .position(|tracked| tracked.source == ContactSource::Touch(id))
                {
                    self.update(
                        index,
                        position,
                        match phase {
                            TouchPhase::Move => Phase::Changed,
                            TouchPhase::Up => Phase::Ended,
                            TouchPhase::Cancel => Phase::Cancelled,
                            TouchPhase::Down => unreachable!(),
                        },
                    );
                }
            }
            Input::MouseLeave => self.mouse_position = None,
            &Input::Scroll {
                position,
                delta,
                phase,
                continuous,
                ..
            } => {
                self.mouse_position = Some(position);
                let previous = self.scroll.filter(|scroll| scroll.active);
                let cancelled = self.scroll.and_then(|scroll| scroll.cancelled);
                let continuing = continuous && phase != ScrollPhase::Started && previous.is_some();
                // a continuous ending without a sequence has nothing to end
                let stray = continuous && matches!(phase, ScrollPhase::Ended | ScrollPhase::Cancelled) && !continuing;
                self.scroll = Some(TrackedScroll {
                    target: if continuing {
                        previous.and_then(|scroll| scroll.target)
                    } else {
                        self.target(position, nodes)
                    },
                    owner: previous.filter(|_| continuing).and_then(|scroll| scroll.owner),
                    event: (!stray).then_some(ScrollEvent {
                        phase: match phase {
                            ScrollPhase::Started => Phase::Started,
                            ScrollPhase::Moved => Phase::Changed,
                            ScrollPhase::Ended => Phase::Ended,
                            ScrollPhase::Cancelled => Phase::Cancelled,
                        },
                        delta: if phase == ScrollPhase::Cancelled {
                            Point::ZERO
                        } else {
                            delta
                        },
                        continuous,
                    }),
                    active: continuous && matches!(phase, ScrollPhase::Started | ScrollPhase::Moved),
                    cancelled: previous
                        .filter(|_| !continuing)
                        .and_then(|scroll| scroll.owner)
                        .or(cancelled),
                });
            }
            Input::Cancel => {
                self.mouse_position = None;
                for index in 0..self.contacts.len() {
                    self.update(index, self.contacts[index].position, Phase::Cancelled);
                }
                if let Some(scroll) = &mut self.scroll {
                    scroll.active = false;
                    scroll.event = Some(ScrollEvent {
                        phase: Phase::Cancelled,
                        delta: Point::ZERO,
                        continuous: true,
                    });
                }
            }
            Input::None | Input::Text(_) | Input::Key(_) => {}
        }
        let hover = self.mouse_position.and_then(|position| self.target(position, nodes));
        for index in 0..self.contacts.len() {
            self.contacts[index].hit = self.target(self.contacts[index].position, nodes);
        }
        self.deadline = None;
        let kinds = &mut self.kinds;
        if !self.contacts.is_empty() {
            for index in 0..kinds.slots.len() {
                let slot = kinds.slots[index];
                let end = nodes.get(slot.node as usize).map_or(0, |stored| stored.subtree_end);
                let mut any_pending = false;
                let mut reaches = false;
                for tracked in &self.contacts {
                    if let Route::Pending {
                        target: Some(target), ..
                    } = tracked.route.get()
                    {
                        any_pending = true;
                        if target.reaches(slot.node, end) {
                            reaches = true;
                            break;
                        }
                    }
                }
                if !any_pending {
                    break;
                }
                if !reaches {
                    continue;
                }
                (kinds.kinds[slot.kind as usize].capture)(
                    kinds,
                    index,
                    &mut CaptureCx {
                        owner: Owner {
                            id: slot.id,
                            kind: slot.kind,
                        },
                        node: slot.node,
                        end,
                        contacts: &self.contacts,
                        deadline: &mut self.deadline,
                        time,
                        slop: self.slop,
                    },
                );
            }
        }
        // an uncaptured primary press or touch release clears focus unless a focusable widget takes it
        if self.contacts.iter().any(|tracked| {
            matches!(tracked.route.get(), Route::Pending { .. })
                && match tracked.source {
                    ContactSource::Mouse(MouseButton::Primary) => tracked.phase == Phase::Started,
                    ContactSource::Touch(_) => tracked.phase == Phase::Ended,
                    ContactSource::Mouse(_) => false,
                }
        }) {
            self.focused = None;
        }
        let mut focus_taken = false;
        for index in 0..kinds.slots.len() {
            let slot = kinds.slots[index];
            (kinds.kinds[slot.kind as usize].update)(
                kinds,
                index,
                &mut InteractCx {
                    owner: Owner {
                        id: slot.id,
                        kind: slot.kind,
                    },
                    node: slot.node,
                    end: nodes.get(slot.node as usize).map_or(0, |stored| stored.subtree_end),
                    contacts: &self.contacts,
                    scroll: &mut self.scroll,
                    focused: &mut self.focused,
                    focus_taken: &mut focus_taken,
                    hover,
                    deadline: &mut self.deadline,
                    input,
                    time,
                    slop: self.slop,
                },
            );
        }
        self.keys.winner = None;
        if let Some(event) = keyboard_event(input) {
            let focused = self
                .focused
                .and_then(|id| slots.node(id))
                .map(|node| node.index() as u32);
            let floor = focused.map_or(0, |node| floor(nodes, node));
            let mut best: Option<((u8, u32), Call)> = None;
            for slot in &self.keys.slots {
                let Some(node) = slots.node(slot.call.owner) else {
                    continue;
                };
                let Some(stored) = nodes.get(node.index()) else {
                    continue;
                };
                let index = node.index() as u32;
                let priority = match slot.route {
                    KeyRoute::Focused if focused == Some(index) => (0u8, u32::MAX - index),
                    KeyRoute::Bubble
                        if focused.is_some_and(|target| {
                            floor <= index && index <= target && target <= stored.subtree_end
                        }) =>
                    {
                        (0u8, u32::MAX - index)
                    }
                    KeyRoute::Global => (1u8, 0),
                    _ => continue,
                };
                if best.is_none_or(|(best_priority, _)| priority < best_priority)
                    && (slot.check)(&self.keys.matchers, slot.offset, event)
                {
                    best = Some((priority, slot.call));
                }
            }
            self.keys.winner = best.map(|(_, call)| call);
        }
        self.keys.slots.clear();
        self.keys.matchers.clear();
        if let Some(scroll) = &mut self.scroll {
            scroll.cancelled = None;
        }
    }

    pub fn contact_position(&self, id: ContactId) -> Option<Point<T>> {
        self.contacts
            .iter()
            .find(|contact| contact.id == id)
            .map(|contact| contact.position)
    }

    fn target(&self, position: Point<T>, nodes: &[StoredNode]) -> Option<HitTarget> {
        hit(&self.hits, &self.clips, position).map(|hit| HitTarget {
            id: hit.id,
            node: hit.node,
            floor: floor(nodes, hit.node),
        })
    }

    fn press(&mut self, source: ContactSource, position: Point<T>, time: Duration, nodes: &[StoredNode]) {
        for index in 0..self.contacts.len() {
            if self.contacts[index].source == source {
                self.update(index, self.contacts[index].position, Phase::Cancelled);
            }
        }
        // ids wrap past zero, only live contacts need distinct ids
        let id = NonZeroU32::new(self.next_contact.wrapping_add(1)).unwrap_or(NonZeroU32::MIN);
        self.next_contact = id.get();
        let target = self.target(position, nodes);
        self.contacts.push(TrackedContact {
            id: ContactId(id),
            source,
            route: Cell::new(Route::Pending { target, claim: None }),
            phase: Phase::Started,
            origin: position,
            position,
            delta: Point::ZERO,
            started: time,
            hit: None,
        });
    }

    fn update(&mut self, index: usize, position: Point<T>, phase: Phase) {
        let tracked = &mut self.contacts[index];
        if matches!(tracked.phase, Phase::Ended | Phase::Cancelled) {
            return;
        }
        tracked.delta = if phase == Phase::Cancelled {
            Point::ZERO
        } else {
            Point::new(position.x - tracked.position.x, position.y - tracked.position.y)
        };
        tracked.position = position;
        tracked.phase = phase;
    }
}

pub fn resolve<C: Context>(tree: &mut Tree<C>) {
    let retained = &mut tree.interaction.kinds;
    let Kinds {
        slots,
        kinds,
        state,
        dead,
        ..
    } = retained;
    let before = slots.len();
    slots.retain(|slot| slot.order != UNRESOLVED);
    let removed = before - slots.len();
    *dead += removed;
    for slot in slots.iter_mut() {
        slot.node = tree.slots.node(slot.id).map_or(UNRESOLVED, |node| node.index() as u32);
    }
    let nodes = &tree.nodes;
    let key = |slot: &Slot| {
        let end = nodes
            .get(slot.node as usize)
            .map_or(UNRESOLVED, |stored| stored.subtree_end);
        (end, core::cmp::Reverse(slot.node), slot.order)
    };
    // postorder with missing widgets last
    let reordered = !slots.is_sorted_by_key(key);
    if reordered {
        slots.sort_unstable_by_key(key);
    }
    if slots.is_empty() {
        state.clear();
        *dead = 0;
    } else if *dead > slots.len() && state.used() > 4096 {
        let mut compacted = Bump::default();
        for slot in slots.iter_mut() {
            slot.offset = (kinds[slot.kind as usize].copy)(state, slot.offset, &mut compacted);
        }
        *state = compacted;
        *dead = 0;
    }
    // table indices only shift when slots are removed or reordered
    if removed != 0 || reordered {
        retained.rebuild();
    }
    retained.requested = 0;
    for slot in &mut retained.slots {
        slot.order = UNRESOLVED;
        if let Some(stored) = tree.nodes.get_mut(slot.node as usize) {
            stored.interactive = true;
        }
    }
    let nodes = &tree.nodes;
    let slots = &tree.slots;
    let node = |id| {
        slots
            .node(id)
            .map(NodeId::index)
            .filter(|&index| nodes[index].interactive)
    };
    // a target that disappears retires its contacts rather than passing them on
    let rebind = |HitTarget { id, .. }| {
        node(id).map(|index| HitTarget {
            id,
            node: index as u32,
            floor: floor(nodes, index as u32),
        })
    };
    let kinds = &tree.interaction.kinds;
    for tracked in &mut tree.interaction.contacts {
        let route = tracked.route.get_mut();
        *route = match *route {
            Route::Pending {
                target: Some(target),
                claim,
            } => rebind(target).map_or(Route::Retired, |target| Route::Pending {
                target: Some(target),
                claim,
            }),
            Route::Captured { owner }
                if node(owner.id).is_none() || kinds.find(owner.id, Some(owner.kind)).is_err() =>
            {
                Route::Retired
            }
            route => route,
        };
    }
    tree.interaction.focus_seen = tree.interaction.focused;
    // focus requested during the build applies once it resolves
    match core::mem::replace(&mut tree.focus, FocusRequest::Keep) {
        FocusRequest::Keep => {}
        FocusRequest::Clear => tree.interaction.focused = None,
        FocusRequest::Focus(id) => tree.interaction.focused = Some(id),
    }
    // focus lasts while its node remains in the tree
    if tree.interaction.focused.is_some_and(|id| slots.node(id).is_none()) {
        tree.interaction.focused = None;
    }
    if let Some(scroll) = &mut tree.interaction.scroll {
        scroll.target = scroll.target.and_then(rebind);
        // scroll ownership lasts while its widget and interaction remain
        if scroll
            .owner
            .is_some_and(|owner| node(owner.id).is_none() || kinds.find(owner.id, Some(owner.kind)).is_err())
        {
            // cancel the owner while keeping the rest of its sequence from reaching another widget
            scroll.cancelled = scroll.owner.take();
            scroll.event = None;
            scroll.target = None;
        }
    }
    tree.interaction.hits.clear();
    if !tree.interaction.kinds.slots.is_empty() {
        let count = tree.nodes.len();
        let placements = &tree.placements[..count];
        let mut collect = {
            #[inline(always)] // keep hit collection inside the node loop
            |index: usize, stored: &StoredNode, area: Rect<C::Scalar>| {
                let id = stored.id;
                if !stored.interactive {
                    return;
                }
                let hit = stored
                    .aux
                    .index()
                    .map_or(Sides::all(C::Scalar::ZERO), |index| tree.aux[index].hit);
                let area = Rect::new(
                    area.x - hit.left,
                    area.y - hit.top,
                    area.width + hit.left + hit.right,
                    area.height + hit.top + hit.bottom,
                );
                let clip = if tree.resolved_clips.is_empty() {
                    ResolvedClipId::NONE
                } else {
                    tree.resolved_clips[index]
                };
                let clip_bounds = clip
                    .index()
                    .map_or(tree.screen, |clip| tree.interaction.clips[clip].bounds);
                tree.interaction.hits.push(HitItem {
                    id,
                    area: area.intersection(clip_bounds).unwrap_or_default(),
                    clip,
                    node: index as u32,
                });
            }
        };
        if tree.paint_order.is_empty() {
            for (index, (stored, &area)) in nodes.iter().zip(placements).enumerate() {
                collect(index, stored, area);
            }
        } else {
            for id in &tree.paint_order[..count] {
                collect(id.index(), &nodes[id.index()], placements[id.index()]);
            }
        }
    }
}

fn hit<T: Scalar>(hits: &[HitItem<T>], clips: &[ResolvedClip<T>], position: Point<T>) -> Option<HitItem<T>> {
    hits.iter()
        .rev()
        .find(|hit| {
            if !hit.area.contains(position) {
                return false;
            }
            let mut clip = hit.clip;
            while let Some(index) = clip.index() {
                let ResolvedClip {
                    area, radius, parent, ..
                } = clips[index];
                if !area.contains(position) {
                    return false;
                }
                if radius == Corners::all(T::ZERO) {
                    clip = parent;
                    continue;
                }
                let left = (position.x - area.x).to_f32();
                let right = (area.x.endpoint(area.width) - position.x).to_f32();
                let top = (position.y - area.y).to_f32();
                let bottom = (area.y.endpoint(area.height) - position.y).to_f32();
                // the corner of the quadrant holding the position
                let radius = match (left < right, top < bottom) {
                    (true, true) => radius.top_left,
                    (false, true) => radius.top_right,
                    (false, false) => radius.bottom_right,
                    (true, false) => radius.bottom_left,
                };
                let radius = radius.to_f32().min(area.width.min(area.height).to_f32() * 0.5).max(0.0);
                let x = (radius - left.min(right)).max(0.0);
                let y = (radius - top.min(bottom)).max(0.0);
                if x * x + y * y > radius * radius {
                    return false;
                }
                clip = parent;
            }
            true
        })
        .copied()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Owner {
    id: Id,
    kind: u16,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Route {
    Pending {
        target: Option<HitTarget>,
        claim: Option<Id>,
    },
    Captured {
        owner: Owner,
    },
    Retired,
}

/// a pending contact's deepest widget and its node in the previous layout
#[derive(Clone, Copy, Debug, PartialEq)]
struct HitTarget {
    id: Id,
    node: u32,
    // the nearest node at or above it moved by Ui::parent, which its input does not leave
    floor: u32,
}

impl HitTarget {
    // whether its input reaches a widget spanning these nodes
    fn reaches(self, node: u32, end: u32) -> bool {
        self.floor <= node && node <= self.node && self.node <= end
    }
}

pub fn floor(nodes: &[StoredNode], mut node: u32) -> u32 {
    while node != 0 && !nodes[node as usize].moved {
        node = nodes[node as usize].parent.index() as u32;
    }
    node
}

struct TrackedContact<T> {
    id: ContactId,
    source: ContactSource,
    route: Cell<Route>,
    phase: Phase,
    origin: Point<T>,
    position: Point<T>,
    delta: Point<T>,
    started: Duration,
    // widget under the position in the previous layout
    hit: Option<HitTarget>,
}

#[derive(Clone, Copy)]
struct TrackedScroll {
    // node under the pointer when the sequence started
    target: Option<HitTarget>,
    owner: Option<Owner>,
    event: Option<ScrollEvent>,
    active: bool,
    cancelled: Option<Owner>,
}

#[derive(Clone, Copy)]
struct HitItem<T> {
    id: Id,
    area: Rect<T>,
    clip: ResolvedClipId,
    node: u32,
}

/// retained interaction kinds and their state
#[derive(Default)]
struct Kinds<T> {
    // sorted by postorder and request order, then slots added by the current build
    slots: Vec<Slot>,
    // slot indices, at most half full
    table: Vec<u32>,
    requested: u32,
    kinds: Vec<Kind<T>>,
    // compacted when dead slots outnumber live ones
    state: Bump,
    dead: usize,
}

impl<T> Kinds<T> {
    #[inline(never)]
    fn register(&mut self, type_id: TypeId, update: UpdateFn<T>, capture: CaptureFn<T>, copy: CopyFn) -> u16 {
        let kind = self
            .kinds
            .iter()
            .position(|kind| kind.type_id == type_id)
            .unwrap_or_else(|| {
                assert!(self.kinds.len() <= u16::MAX as usize, "too many interaction kinds");
                self.kinds.push(Kind {
                    type_id,
                    update,
                    capture,
                    copy,
                });
                self.kinds.len() - 1
            });
        kind as u16
    }

    #[cold]
    #[inline(never)]
    fn insert_requested(&mut self, bucket: usize, id: Id, kind: u16, offset: u32) {
        let order = self.requested;
        self.requested += 1;
        let index = self.slots.len();
        assert!(index < UNRESOLVED as usize, "too many interaction slots");
        self.slots.push(Slot {
            id,
            node: UNRESOLVED,
            offset,
            order,
            kind,
        });
        if self.slots.len() > self.table.len() / 2 {
            self.rebuild();
        } else {
            self.table[bucket] = index as u32;
        }
    }

    fn get<C: Context<Scalar = T>, K: Interact<C>>(&self, index: usize) -> &(K, K::State, K::Response) {
        let slot = &self.slots[index];
        assert_eq!(
            self.kinds[slot.kind as usize].type_id,
            TypeId::of::<K>(),
            "interaction kind mismatch"
        );
        // safety: the slot is live and its kind was checked above
        unsafe { self.state.get(Offset::new(slot.offset)) }
    }

    fn get_mut<C: Context<Scalar = T>, K: Interact<C>>(&mut self, index: usize) -> &mut (K, K::State, K::Response) {
        let slot = &self.slots[index];
        assert_eq!(
            self.kinds[slot.kind as usize].type_id,
            TypeId::of::<K>(),
            "interaction kind mismatch"
        );
        // safety: the slot is live and its kind was checked above
        unsafe { self.state.get_mut(Offset::new(slot.offset)) }
    }

    // slot index on a hit, insertion bucket on a miss
    fn find(&self, id: Id, kind: Option<u16>) -> Result<usize, usize> {
        if self.table.is_empty() {
            return Err(0);
        }
        let bucket = self.probe(id, kind);
        match self.table[bucket] {
            UNRESOLVED => Err(bucket),
            index => Ok(index as usize),
        }
    }

    fn rebuild(&mut self) {
        let len = self.slots.len();
        if len == 0 {
            self.table.clear();
            return;
        }
        // grow above half full and shrink below one eighth
        // to avoid resizing on small count changes
        if len < self.table.len() / 8 {
            self.table.truncate((len * 2).next_power_of_two());
        }
        self.table.fill(UNRESOLVED);
        if len > self.table.len() / 2 {
            self.table.resize((len * 2).next_power_of_two(), UNRESOLVED);
        }
        for (index, slot) in self.slots.iter().enumerate() {
            let bucket = self.probe(slot.id, Some(slot.kind));
            self.table[bucket] = index as u32;
        }
    }

    fn probe(&self, id: Id, kind: Option<u16>) -> usize {
        let mask = self.table.len() - 1;
        // dense slots with several kinds each would cluster, so the slot is mixed
        let mixed = u64::from(id.slot).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut bucket = (mixed >> (64 - self.table.len().trailing_zeros())) as usize;
        loop {
            let index = self.table[bucket];
            if index == UNRESOLVED {
                return bucket;
            }
            let slot = &self.slots[index as usize];
            if slot.id == id && kind.is_none_or(|kind| slot.kind == kind) {
                return bucket;
            }
            bucket = (bucket + 1) & mask;
        }
    }
}

#[derive(Clone, Copy)]
struct Slot {
    id: Id,
    // in the latest build, or unresolved for a named widget missing from it
    node: u32,
    offset: u32,
    // first request in the current build, or unresolved when unrequested
    order: u32,
    kind: u16,
}

struct Kind<T> {
    type_id: TypeId,
    update: UpdateFn<T>,
    capture: CaptureFn<T>,
    copy: CopyFn,
}

type UpdateFn<T> = fn(&mut Kinds<T>, usize, &mut InteractCx<'_, T>);
type CaptureFn<T> = fn(&Kinds<T>, usize, &mut CaptureCx<'_, T>);
type CopyFn = fn(&Bump, u32, &mut Bump) -> u32;

fn keyboard_event<T>(input: &Input<T>) -> Option<KeyboardEvent<'_>> {
    match input {
        Input::Key(key) => Some(KeyboardEvent::Key(*key)),
        Input::Text(text) => Some(KeyboardEvent::Text(text.as_str())),
        _ => None,
    }
}

#[derive(Default)]
struct KeyRouter {
    slots: Vec<KeySlot>,
    matchers: Bump,
    winner: Option<Call>,
}

#[derive(Clone, Copy)]
struct KeySlot {
    call: Call,
    route: KeyRoute,
    check: fn(&Bump, u32, KeyboardEvent<'_>) -> bool,
    offset: u32,
}
