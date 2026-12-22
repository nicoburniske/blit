//! a small immediate-mode library for building user interfaces
//!
//! # frame lifecycle
//!
//! every frame builds the [`Tree`] from scratch, then lays it out and paints it
//!
//! 1. [`Tree::build`] builds the node tree. nodes are added and described, but nothing is sized
//!    or drawn yet. a node defers its own content to closures from [`Ui::measure`] and
//!    [`Ui::paint`]
//! 2. [`Tree::layout`] sizes and positions every node, running each layout and measure closure
//! 3. [`Tree::paint`] runs each paint closure with its node's solved area
//!
//! unlike cursor based immediate mode libraries, [`Ui`] is **not** a shared cursor for the entire frame.
//! each [`Ui`] is a handle to a single node while it is being built, used to configure its
//! properties, content, interactions, and layout
//!
//! # layout
//!
//! a node arranges its children with the [`Layout`] from [`Ui::layout`]. each child can pass
//! the layout a [`Layout::Item`] through [`Child::item`]
//!
//! a layout works one axis at a time
//!
//! - [`Layout::fit`] reports the smallest and natural extents of the content
//! - [`Layout::distribute`] splits the final extent and positions the children
//!
//! [`Ui::place`] positions a node outside its parent's flow, relative to a target node, with a
//! [`Place`]. popovers use this
//!
//! # interaction
//!
//! [`Ui::interact`] adds an [`Interact`] to a node and returns its latest response.
//! interactions run before each build using the last build's layout, so a widget sees this
//! frame's input while it builds
//!
//! # identity
//!
//! every node receives a stable [`Id`] matched across frames without hashing:
//!
//! - **call site** ([`Container::child`]): matches by parent and source location. components
//!   should take their own [`Ui`] rather than a parent [`Container`] so each caller's call site
//!   keeps its own identity as siblings come and go, and the component stays independent of its
//!   parent's [`Layout`]
//! - **keyed** ([`Child::key`]): matches by an integer [`Key`] in a [`Scope`] (from [`Ui::scope`]
//!   or [`Scope::ROOT`]), for dynamic lists or nodes that move between parents
//!
//! [`Ui::resolve`] looks up a keyed node's [`Id`] ahead of time and [`Ui::node`] queries its
//! previous area or attaches interactions by [`Id`]. an [`Id`] expires once its node is neither
//! built nor referenced for a frame, so resolve it each frame rather than storing [`Id`]s
//!
//! **call site**
//!
//! ```
//! # use blit::{Context, Ui};
//! fn button<C: Context>(mut ui: Ui<'_, C>) {
//!     ui.insert(());
//! }
//!
//! fn toolbar<C: Context>(ui: Ui<'_, C>, show_extra: bool) {
//!     let mut row = ui.layout(());
//!     if show_extra {
//!         button(row.child().ui());
//!     }
//!     // distinct call site, so this button keeps its identity when show_extra toggles
//!     button(row.child().ui());
//! }
//! ```
//!
//! **keyed**
//!
//! ```
//! # use blit::{Context, Ui};
//! fn list<C: Context>(mut ui: Ui<'_, C>, rows: &[u32]) {
//!     let scope = ui.scope();
//!     let mut column = ui.layout(());
//!     for &row in rows {
//!         // keyed by row, so each keeps its state when the list reorders
//!         column.child().key(scope, row).insert(());
//!     }
//! }
//! ```
//!
//! # context
//!
//! everything is generic over a [`Context`], which carries frame wide resources such as a
//! renderer, theme, or asset cache into every widget, layout and paint closure. keep application
//! state in your app and pass it down explicitly. a context opts into capabilities:
//!
//! - [`Paint<T>`](Paint) draws command `T`. paint callbacks send commands through it
//! - [`HasFrameStore`] provides a [`FrameStore`] for data that lasts the whole frame
//!
//! # storage
//!
//! blit provides two ways to store temporary data without allocating:
//!
//! - [`Scratch`] lasts until the current scope ends
//!   - [`Ui::scratch`]
//!   - [`LayoutCx::scratch`]
//!   - [`PaintCx::scratch`]
//! - [`FrameSlice`] lasts the whole frame. use it for data a draw command reads later
//!   - [`HasFrameStore`]
//!
//! # no_std
//!
//! blit is `no_std` and requires `alloc`.
//!
//! on targets without 32 bit atomics the binary must register an epoch source with
//! [`frame_epoch!`] for [`FrameStore`]

#![no_std]

extern crate alloc;

pub use self::{
    animation::{Animated, Animation, Easing, Motion, MotionProps, Spring, Tween},
    frame_store::{FrameSlice, FrameSliceBuilder, FrameStore, FrameStoreMut, HasFrameStore},
    geometry::{
        Constraints, Corners, LogicalPoint, LogicalRect, LogicalSize, PhysicalPoint, PhysicalRect, PhysicalSize, Point,
        Rect, Scalar, Scale2, Sides, Size,
    },
    interact::{
        CaptureCx, Contact, ContactId, ContactSource, Contacts, Interact, InteractCx, Phase, ScrollEvent, Slop,
    },
    keyboard::{KeyMatch, KeyRoute, KeyboardEvent, Shortcut},
    layout::{Axis, Children, Fit, Layout, LayoutCx, Place, PlaceCx},
    node::NodeId,
    paint::PaintCx,
    scratch::{Scratch, ScratchBuffer, ScratchStr, StrSource},
    timer::Timer,
    ui::{Child, Container, NodeRef, Ui},
};

mod animation;
mod arena;
mod frame_store;
mod geometry;
mod interact;
mod keyboard;
mod layout;
mod macros;
mod math;
mod node;
mod paint;
mod scratch;
mod timer;
mod ui;

pub mod input;

#[doc(hidden)]
pub mod internal;

use alloc::vec::Vec;
use core::{
    any::TypeId,
    cell::{Cell, UnsafeCell},
    marker::PhantomData,
    num::NonZeroU32,
    panic::Location,
    time::Duration,
};

use self::{
    animation::{MotionState, animate_target},
    arena::{BumpArena, BumpId},
    input::{Input, KeyInput, MouseButton, ScrollPhase, TouchPhase},
    interact::InteractionState,
    internal::{
        animator::Animator,
        bump::{Bump, Offset},
    },
    keyboard::KeyRouter,
    node::*,
    timer::TimerState,
    ui::BuildState,
};

/// resources shared by every widget, layout and painter in a frame
pub trait Context {
    /// coordinate type for all frame geometry
    type Scalar: Scalar;

    /// the node built at `location` repeats `key` in `scope` and takes a fresh id instead
    fn duplicate_key(&mut self, _scope: Scope, _key: u64, _location: &'static Location<'static>) {}
}

impl Context for () {
    type Scalar = f32;
}

/// accepts one kind of drawing operation in frame coordinates
pub trait Paint<T>: Context {
    /// area supplies placement and dimensions while the operation defines any outsets
    fn paint(&mut self, area: Rect<Self::Scalar>, command: &T);
}

/// attaches visuals or behavior to a node through [`Ui::insert`]
///
/// borrows `&mut Ui` so it cannot change the node's layout or placement, allowing multiple
/// pieces to layer on the same node
pub trait Content<C: Context> {
    fn insert(self, ui: &mut Ui<'_, C>);
}

/// stable identity for a node across frames, see [`crate#identity`]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id {
    slot: u32,
    generation: NonZeroU32,
}

impl Id {
    /// the tree root
    pub const ROOT: Self = Self {
        slot: 0,
        generation: NonZeroU32::MIN,
    };
}

/// a space of keys, so keys from unrelated code never meet
///
/// [`Ui::scope`] makes one owned by a node and a call site, and [`Scope::ROOT`] belongs to the app
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Scope(Id);

impl Scope {
    /// the app's own scope, which widgets leave alone
    pub const ROOT: Self = Self(Id::ROOT);
}

/// a key in a [`Scope`], any integer widened so one value names one node whatever its type
pub trait Key: Copy {
    fn value(self) -> u64;
}

macro_rules! key {
    ($($integer:ty),*) => {$(
        impl Key for $integer {
            fn value(self) -> u64 {
                self as u64
            }
        }
    )*};
}

key!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);

impl<C: Context> Content<C> for () {
    fn insert(self, _: &mut Ui<'_, C>) {}
}

// repr(C) locks field order so the hot build fields stay packed at the front
#[repr(C)]
pub struct Tree<C: Context> {
    //
    // build
    //
    nodes: Vec<StoredNode>,
    old_nodes: Vec<StoredNode>,
    // how each node was told apart from its siblings, kept apart so nodes fit one cache line
    marks: Vec<Mark>,
    old_marks: Vec<Mark>,
    /// call sites of children under the open nodes
    sites: Vec<Site>,
    placements: Vec<Rect<C::Scalar>>,
    old_placements: Vec<Rect<C::Scalar>>,
    // sparse paint order offsets, empty when all zero
    z_indices: Vec<i16>,
    // each node's clip, resolved after layout, empty when no clips
    resolved_clips: Vec<ResolvedClipId>,
    measures: Vec<StoredMeasure<C>>,
    paints: Vec<StoredPaint<C>>,
    aux: Vec<Aux<C::Scalar>>,
    places: Vec<StoredPlace<C>>,
    node_motions: Vec<NodeMotion>,
    /// nodes in paint order, empty when tree order
    paint_order: Vec<NodeId>,

    //
    // retained state
    //
    slots: Slots,
    interaction: InteractionState<C::Scalar>,
    keys: KeyRouter,
    animations: CallTable<Animator<f32, 1>>,
    // the scopes made by call sites, sorted by call
    scopes: Vec<CallScope>,
    motions: Vec<MotionState<C::Scalar>>,
    timers: CallTable<TimerState>,
    /// focus requested during this build, applied once it resolves
    focus: FocusRequest,

    //
    // node kinds & storage
    //
    layout_kinds: Vec<LayoutKind<C>>,
    bump: BumpArena,
    scratch: ScratchBuffer,

    //
    // frame inputs
    //
    time: Duration,
    screen: Rect<C::Scalar>,

    //
    // flags, grouped at the end to avoid padding under repr(C)
    //
    has_custom_order: bool,
    has_clips: bool,
    resized: bool,
    frame_requested: bool,
    discarded: bool,
    /// the next frame updates interactions against this layout
    settle: bool,
}

impl<C: Context> Tree<C> {
    pub fn new(size: Size<C::Scalar>) -> Self {
        Self {
            nodes: Vec::new(),
            old_nodes: Vec::new(),
            marks: Vec::new(),
            old_marks: Vec::new(),
            sites: Vec::new(),
            placements: Vec::new(),
            old_placements: Vec::new(),
            z_indices: Vec::new(),
            resolved_clips: Vec::new(),
            measures: Vec::new(),
            paints: Vec::new(),
            aux: Vec::new(),
            places: Vec::new(),
            node_motions: Vec::new(),
            paint_order: Vec::new(),

            slots: Slots::default(),
            interaction: InteractionState::default(),
            keys: KeyRouter::default(),
            animations: CallTable::default(),
            scopes: Vec::new(),
            motions: Vec::new(),
            timers: CallTable::default(),
            focus: FocusRequest::Keep,

            layout_kinds: Vec::new(),
            bump: BumpArena::default(),
            scratch: ScratchBuffer::default(),

            time: Duration::ZERO,
            screen: Rect::new(C::Scalar::ZERO, C::Scalar::ZERO, size.width, size.height),

            has_custom_order: false,
            has_clips: false,
            resized: false,
            frame_requested: true,
            discarded: false,
            settle: false,
        }
    }

    /// updates the root viewport size for subsequent builds
    pub fn set_size(&mut self, size: Size<C::Scalar>) {
        if self.screen.size() != size {
            self.screen = Rect::new(C::Scalar::ZERO, C::Scalar::ZERO, size.width, size.height);
            self.resized = true;
            self.settle = false;
            self.frame_requested = true;
        }
    }

    /// sets the touch and mouse drag slop used by interactions
    pub fn set_slop(&mut self, slop: Slop<C::Scalar>) {
        self.interaction.slop = slop;
    }

    /// rebuilds the tree for one input
    ///
    /// may run `build` more than once if a widget calls [`Ui::discard_frame`]
    ///
    /// call [`Self::layout`] after every build, as the next build reads that layout
    pub fn build(
        &mut self,
        context: &mut C,
        time: Duration,
        mut input: Input<C::Scalar>,
        mut build: impl FnMut(Ui<'_, C>),
    ) {
        const MAX_DISCARDS: u8 = 3;
        let mut discards = 0u8;
        loop {
            // interactions update against the previous layout, so every frame settles in one more
            // unless nothing but settling built it
            let settling = match input {
                Input::None if discards == 0 => {
                    core::mem::take(&mut self.settle)
                        && !self.resized
                        && self.next_wake().is_none_or(|wake| wake > time)
                }
                _ => false,
            };
            self.settle = !settling;
            self.frame_requested = false;
            self.discarded = false;
            // interactions update against the previous build's nodes
            self.interaction.begin(&input, time, &self.nodes);
            self.keys.begin(
                &input,
                self.interaction.focused,
                &self.nodes,
                &self.slots,
                &self.paint_order,
            );
            core::mem::swap(&mut self.nodes, &mut self.old_nodes);
            core::mem::swap(&mut self.marks, &mut self.old_marks);
            core::mem::swap(&mut self.placements, &mut self.old_placements);
            self.nodes.clear();
            self.marks.clear();
            self.placements.clear();
            self.z_indices.clear();
            self.has_custom_order = false;
            self.has_clips = false;
            self.slots.begin();
            self.focus = FocusRequest::Keep;
            self.measures.clear();
            self.paints.clear();
            self.aux.clear();
            self.places.clear();
            self.node_motions.clear();
            self.sites.clear();
            self.bump.clear();
            for kind in &mut self.layout_kinds {
                kind.default_item = BumpId::NONE;
            }
            self.paint_order.clear();
            self.time = time;
            for state in &mut self.motions {
                state.seen = false;
            }

            let root = self.push_node(None, Id::ROOT, Mark::Named);
            let mut state = BuildState {
                input,
                scratch: core::mem::take(&mut self.scratch),
                animations: self.animations.begin(),
                timers: self.timers.begin(),
            };
            let old = self.slots.old(Id::ROOT).map_or(Slots::NONE, |node| node as u32);
            build(Ui::new(self, context, &state, root, old));
            state.scratch.reset();
            self.scratch = state.scratch;
            self.animations = state.animations.finish();
            self.timers = state.timers.finish();
            // a scope this build did not make dies with the next one
            let slots = &self.slots;
            self.scopes.retain(|scope| slots.is_kept(scope.id));
            assert_eq!(
                self.nodes[0].subtree_end as usize,
                self.nodes.len() - 1,
                "a frame must have exactly one root"
            );
            if self.discarded {
                if discards < MAX_DISCARDS {
                    // a discarded layout only measures for its rebuild so motions and resizes wait for the painted one
                    self.resolve_layout(context, false);
                    discards += 1;
                    input = Input::None;
                    continue;
                }
                self.frame_requested = true;
            }
            return;
        }
    }

    /// resolves layout, positioning, clipping and interaction for the built tree
    pub fn layout(&mut self, context: &mut C) {
        self.resolve_layout(context, true);
    }

    /// paints the resolved tree and releases its retained values
    pub fn paint(
        &mut self,
        context: &mut C,
        push_clip: impl FnMut(&mut C, Rect<C::Scalar>, Corners<C::Scalar>),
        pop_clip: impl FnMut(&mut C),
    ) {
        let mut bump = core::mem::take(&mut self.bump);
        let mut scratch = core::mem::take(&mut self.scratch);
        paint::paint(self, &bump, &scratch, context, push_clip, pop_clip);
        scratch.reset();
        self.scratch = scratch;
        bump.clear();
        self.bump = bump;
    }

    /// when the next frame is due, which is the last build's time while one is pending
    pub fn next_wake(&self) -> Option<Duration> {
        if self.frame_requested || self.settle {
            return Some(self.time);
        }
        let now = self.time.as_nanos() as u64;
        self.animations
            .values()
            .filter_map(Animator::start_time)
            .chain(self.motions.iter().filter_map(|state| state.animator.start_time()))
            .chain(self.timers.values().filter_map(TimerState::next_wake))
            // a moving curve started in the past and needs a frame now
            .map(|wake| Duration::from_nanos(wake.max(now)))
            .chain(self.interaction.deadline)
            .min()
    }

    pub fn request_frame(&mut self) {
        self.frame_requested = true;
    }

    /// returns the area of the node with `id` in the latest layout
    ///
    /// valid after [`Self::layout`]
    pub fn area(&self, id: Id) -> Option<Rect<C::Scalar>> {
        let node = self.slots.node(id)?;
        self.placements.get(node.index()).copied()
    }

    /// the id keyed `key` in `scope`, if anything holds it
    pub fn find(&self, scope: Scope, key: impl Key) -> Option<Id> {
        self.slots.find(scope.0, key.value())
    }
}

//
// internals
//

impl<C: Context> Tree<C> {
    fn resolve_layout(&mut self, context: &mut C, commit: bool) {
        let bump = core::mem::take(&mut self.bump);
        let mut scratch = core::mem::take(&mut self.scratch);
        layout::resolve(
            self,
            &bump,
            &scratch,
            context,
            NodeId::new(0),
            Constraints::tight(self.screen.size()),
            commit,
        );
        if commit {
            self.resized = false;
        }
        layout::position(self);
        for state in &mut self.motions {
            state.flying &= state.is_active();
        }
        // a lifted node paints above everything under its lift target while it flies to a new reference
        for index in 0..self.node_motions.len() {
            let NodeMotion {
                node,
                motion: Motion { lift: Some(lift), .. },
            } = self.node_motions[index]
            else {
                continue;
            };
            let id = self.nodes[node.index()].id;
            let flying = self
                .motions
                .binary_search_by_key(&id, |state| state.id)
                .is_ok_and(|state| self.motions[state].flying);
            // a target that was not built before the node leaves it with its own parent
            if flying && let Some(parent) = ui::resolve_target(self, node, lift) {
                self.aux_mut(node).visual_parent = parent;
                self.set_z_index(node, i16::MAX);
                self.has_custom_order = true;
            }
        }
        paint::resolve_order(self, &scratch);
        paint::resolve_clips(self);
        // interactions bind against this build
        interact::resolve(self);
        self.animations.retain_seen();
        if commit {
            self.motions.retain(|state| state.seen);
        }
        self.timers.retain_seen();
        scratch.reset();
        self.scratch = scratch;
        self.bump = bump;
    }

    /// pushes a node and assigns `id` to it
    #[inline(always)] // fold parent branch into spawn_site and spawn_keyed
    fn push_node(&mut self, parent: Option<NodeId>, id: Id, mark: Mark) -> NodeId {
        let node = NodeId::new(self.nodes.len());
        let place_scope = parent.map_or(node, |parent| self.nodes[parent.index()].place_scope);
        self.slots.set(id, node);
        self.marks.push(mark);
        self.nodes.push(StoredNode {
            id,
            parent: parent.unwrap_or(node),
            subtree_end: node.index() as u32,
            first_measure: StoredMeasureId::NONE,
            last_paint: StoredPaintId::NONE,
            layout: BumpId::NONE,
            layout_kind: 0,
            aux: AuxId::NONE,
            place: PlaceId::NONE,
            place_scope,
            item: BumpId::NONE,
            target: parent.unwrap_or(node),
            interactive: false,
            moved: false,
        });
        node
    }

    fn set_z_index(&mut self, node: NodeId, z_index: i16) {
        if z_index != 0 {
            self.has_custom_order = true;
        } else if self.z_indices.is_empty() {
            return;
        }
        let index = node.index();
        if self.z_indices.len() <= index {
            self.z_indices.resize(index + 1, 0);
        }
        self.z_indices[index] = z_index;
    }

    fn aux_mut(&mut self, node: NodeId) -> &mut Aux<C::Scalar> {
        let stored = &mut self.nodes[node.index()];
        let index = match stored.aux.index() {
            Some(index) => index,
            None => {
                stored.aux = AuxId::new(self.aux.len());
                self.aux.push(Aux {
                    visual_parent: stored.parent,
                    clip: None,
                    limits: Constraints::new(),
                    padding: Sides::all(C::Scalar::ZERO),
                    hit: Sides::all(C::Scalar::ZERO),
                    motion: NodeMotionId::NONE,
                });
                self.aux.len() - 1
            }
        };
        &mut self.aux[index]
    }
}

#[cfg(doctest)]
#[doc = include_str!("../tests/compile_fail.md")]
mod compile_fail {}
