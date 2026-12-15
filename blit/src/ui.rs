use crate::*;

/// a single node in the tree being built
///
/// component functions should take [`Ui`] rather than [`Container`], see [`crate#identity`]
pub struct Ui<'ui, C: Context> {
    tree: &'ui mut Tree<C>,
    context: &'ui mut C,
    scratch: &'ui ScratchBuffer,
    node: NodeId,
    // this node's stable id
    id: Id,
    // where this node's call sites start in the frame's site stack
    sites: u32,
    // this node in the previous build, and its child to try next
    cursor: Cursor,
    // invariant in 'ui so nested Tree::build handles cannot be swapped through Container::deref_mut
    invariant: PhantomData<fn(&'ui ()) -> &'ui ()>,
}

impl<'ui, C: Context> Ui<'ui, C> {
    /// establishes the current node's layout
    #[inline]
    pub fn layout<L: Layout<C>>(mut self, layout: L) -> Container<'ui, C, L> {
        let kind = self.register_layout_kind(TypeId::of::<L>(), layout::fit::<C, L>, layout::distribute::<C, L>);
        if self.tree.layout_kinds[kind as usize].default_item.offset().is_none() {
            self.tree.layout_kinds[kind as usize].default_item = self.tree.bump.store(L::Item::default());
        }
        let bump_id = self.tree.bump.store(layout);
        let node = &mut self.tree.nodes[self.node.index()];
        node.layout = bump_id;
        node.layout_kind = kind;
        Container {
            ui: self,
            layout: PhantomData,
        }
    }

    /// places this node against `target` outside its parent's flow
    ///
    /// a target not built before this node places it against its parent. does nothing on the root node
    #[inline]
    pub fn place<P: Place<C>>(self, target: Id, place: P) -> Self {
        if self.node.index() == 0 {
            return self;
        }
        let tree = &mut *self.tree;
        let node = self.node;
        let reference = resolve_target(tree, node, target);
        let id = PlaceId::new(tree.places.len());
        tree.places.push(StoredPlace {
            bump_id: tree.bump.store(place),
            run: layout::place::<C, P>,
        });
        let stored = &mut tree.nodes[node.index()];
        stored.target = reference.unwrap_or(stored.parent);
        stored.place = id;
        stored.place_scope = node;
        self
    }

    /// narrows this node's size limits
    pub fn constrain(&mut self, limits: Constraints<C::Scalar>) -> &mut Self {
        geometry::validate_constraints(limits);
        let current = &mut self.tree.aux_mut(self.node).limits;
        *current = Constraints {
            min: current.constrain(limits.min),
            max: current.constrain(limits.max),
        };
        self
    }

    /// animates this node's solved position or size across layout changes
    #[inline]
    pub fn motion(&mut self, motion: Motion) -> &mut Self {
        let tree = &mut *self.tree;
        match tree.aux_mut(self.node).motion.index() {
            Some(index) => tree.node_motions[index].motion = motion,
            None => {
                tree.aux_mut(self.node).motion = NodeMotionId::new(tree.node_motions.len());
                tree.node_motions.push(NodeMotion {
                    node: self.node,
                    motion,
                });
            }
        }
        self
    }

    /// selects the parent for stacking, clipping and containing size
    ///
    /// positioning stays with its anchor. a target not built before this node leaves its own parent
    #[inline]
    pub fn parent(&mut self, target: Id) -> &mut Self {
        if let Some(parent) = resolve_target(self.tree, self.node, target) {
            self.tree.aux_mut(self.node).visual_parent = parent;
            if parent != self.tree.nodes[self.node.index()].parent {
                self.tree.has_custom_order = true;
            }
        }
        self
    }

    /// clips drawing and hit testing of this node and its visual descendants to its area
    #[inline]
    pub fn clip(&mut self) -> &mut Self {
        self.clip_rounded(C::Scalar::ZERO)
    }

    /// clips drawing and hit testing of this node and its visual descendants to its rounded area
    #[inline]
    pub fn clip_rounded(&mut self, radius: impl Into<Corners<C::Scalar>>) -> &mut Self {
        self.tree.aux_mut(self.node).clip = Some(radius.into());
        self.tree.has_clips = true;
        self
    }

    /// sets this node's paint order among its visual siblings
    #[inline]
    pub fn z_index(&mut self, z_index: i16) -> &mut Self {
        self.tree.set_z_index(self.node, z_index);
        self
    }

    /// expands this node's hit test area outward on each side
    #[inline]
    pub fn hit(&mut self, hit: impl Into<Sides<C::Scalar>>) -> &mut Self {
        self.tree.aux_mut(self.node).hit = hit.into();
        self
    }

    /// inserts content into the current node
    #[inline]
    pub fn insert(&mut self, content: impl Content<C>) {
        content.insert(self);
    }

    /// schedules a deferred paint closure on the current node
    #[inline]
    pub fn paint<F>(&mut self, paint: F)
    where
        F: Fn(&mut PaintCx<'_, C>, Rect<C::Scalar>) + 'static,
    {
        paint::insert_paint(self.tree, self.node, paint);
    }

    /// sets this node's static intrinsic content size
    ///
    /// repeated calls combine with `max`
    #[inline]
    pub fn fit(&mut self, fit: Fit<Size<C::Scalar>>) -> &mut Self {
        let fit = layout::normalize_fit(fit);
        let tree = &mut *self.tree;
        let stored = &mut tree.nodes[self.node.index()];
        if let Some(index) = stored.first_measure.index()
            && let StoredMeasure::Static { fit: current, .. } = &mut tree.measures[index]
        {
            current.min = current.min.max(fit.min);
            current.natural = current.natural.max(fit.natural);
        } else {
            let next = stored.first_measure;
            let index = tree.measures.len();
            tree.measures.push(StoredMeasure::Static { fit, next });
            stored.first_measure = StoredMeasureId::new(index, next.is_dynamic());
        }
        self
    }

    /// registers a deferred measurement closure on the current node
    ///
    /// receives the maximum available size, with `None` on unconstrained axes.
    /// measurement may be skipped under tight constraints or when widened past natural width.
    /// painting must not depend on prior measurement.
    #[inline]
    pub fn measure<F>(&mut self, measure: F) -> &mut Self
    where
        F: Fn(&mut C, Size<Option<C::Scalar>>) -> Fit<Size<C::Scalar>> + 'static,
    {
        fn run<C: Context, F>(
            bump: &BumpArena,
            id: BumpId,
            context: &mut C,
            max: Size<Option<C::Scalar>>,
        ) -> Fit<Size<C::Scalar>>
        where
            F: Fn(&mut C, Size<Option<C::Scalar>>) -> Fit<Size<C::Scalar>> + 'static,
        {
            (bump.load::<F>(id))(context, max)
        }

        let tree = &mut *self.tree;
        let id = StoredMeasureId::new(tree.measures.len(), true);
        let node = &mut tree.nodes[self.node.index()];
        // prepended because measurement combines sizes with max
        tree.measures.push(StoredMeasure::Dynamic {
            run: run::<C, F>,
            bump_id: tree.bump.store(measure),
            next: node.first_measure,
        });
        node.first_measure = id;
        self
    }

    /// refers to the node with `id`, which may be built later, and keeps its id through this build
    #[inline]
    pub fn node(&mut self, id: Id) -> NodeRef<'_, C> {
        self.tree.slots.keep(id);
        NodeRef {
            tree: self.tree,
            target: id,
        }
    }

    /// resolves `key` in `scope` to its id, taking a slot if nothing holds it yet
    #[inline]
    pub fn resolve(&mut self, scope: Scope, key: impl Key) -> Id {
        let id = self.tree.slots.name(scope.0, key.value());
        self.tree.slots.keep(id);
        id
    }

    /// a scope for keys of this node and call site, so keys of unrelated code never meet
    ///
    /// scopes made at one call site repeat within a build, told apart by their order
    #[inline]
    #[track_caller]
    pub fn scope(&mut self) -> Scope {
        self.scope_at(Location::caller())
    }

    /// this node's stable id
    pub fn id(&self) -> Id {
        self.id
    }

    /// this node's area from the previous layout
    #[inline]
    pub fn area(&self) -> Option<Rect<C::Scalar>> {
        node_area(self.tree, self.id)
    }

    /// adds `interaction` to this node and returns its latest response
    ///
    /// one interaction of each kind per node, repeated requests share it
    #[inline]
    pub fn interact<K: Interact<C>>(&mut self, interaction: K) -> K::Response {
        let tree = &mut *self.tree;
        tree.interaction.interact::<C, K>(self.id, interaction, tree.time)
    }

    /// animates toward `target`, keyed by this node and call site, then by call order within a frame
    #[inline]
    #[track_caller]
    pub fn animate(&mut self, target: f32, animation: impl Into<Animation>, options: AnimationOptions) -> f32 {
        animate_target(
            self.tree,
            self.id,
            target,
            animation.into(),
            options,
            Location::caller(),
        )
    }

    /// loops `tween` from 0 to 1, keyed by this node and call site
    #[inline]
    #[track_caller]
    pub fn animate_loop(&mut self, tween: Tween) -> f32 {
        animate_loop_target(self.tree, self.id, tween, Location::caller())
    }

    /// fires once, `duration` after this node first calls it from this site or after a reset
    #[inline]
    #[track_caller]
    pub fn timer(&mut self, duration: Duration) -> Timer<'_> {
        timer_target(self.tree, self.id, duration, false, Location::caller())
    }

    /// fires every `period`, counting from when this node first calls it from this site or from a reset
    #[inline]
    #[track_caller]
    pub fn interval(&mut self, period: Duration) -> Timer<'_> {
        timer_target(self.tree, self.id, period, true, Location::caller())
    }

    /// focuses this node from the next build while it requests an interaction
    pub fn focus(&mut self) {
        self.tree.focus = FocusRequest::Focus(self.id);
    }

    /// whether this node holds focus as this build began
    pub fn focused(&self) -> bool {
        self.tree.interaction.focused == Some(self.id)
    }

    /// whether focus changed from the previous build
    pub fn focus_moved(&self) -> bool {
        let interaction = &self.tree.interaction;
        interaction.focused != interaction.focus_seen
    }

    /// clears focus from the next build
    pub fn clear_focus(&mut self) {
        self.tree.focus = FocusRequest::Clear;
    }

    /// the focused node, if it was beneath this one in the previous layout
    #[inline]
    pub fn focus_within(&self) -> Option<Id> {
        let tree = &*self.tree;
        let focused = tree.interaction.focused?;
        let node = tree.slots.old(self.id)?;
        let inside = tree.slots.old(focused)?;
        (node < inside && inside <= tree.old_nodes[node].subtree_end as usize).then_some(focused)
    }

    /// the id of this node's structural parent, or its own for the root
    pub fn parent_id(&self) -> Id {
        let nodes = &self.tree.nodes;
        nodes[nodes[self.node.index()].parent.index()].id
    }

    /// the mouse cursor position, independent of touches
    pub fn mouse_position(&self) -> Option<Point<C::Scalar>> {
        self.tree.interaction.mouse_position
    }

    /// the position of a contact in this frame
    ///
    /// ended and cancelled contacts remain available until the next build
    pub fn contact_position(&self, id: ContactId) -> Option<Point<C::Scalar>> {
        self.tree.interaction.contact_position(id)
    }

    /// this frame's input regardless of focus or claims
    ///
    /// handle keyboard shortcuts through an interaction to respect input routing.
    pub fn input(&self) -> &Input<C::Scalar> {
        &self.tree.input
    }

    /// this frame's root bounds
    pub fn screen(&self) -> Rect<C::Scalar> {
        self.tree.screen
    }

    /// the timestamp of this build
    pub fn time(&self) -> Duration {
        self.tree.time
    }

    /// shared frame context
    pub fn context(&self) -> &C {
        self.context
    }

    /// mutable access to the shared frame context
    pub fn context_mut(&mut self) -> &mut C {
        self.context
    }

    /// schedules another frame to be built
    pub fn request_frame(&mut self) {
        self.tree.request_frame();
    }

    /// temporary storage that stays usable while building this node
    pub fn scratch(&self) -> &'ui ScratchBuffer {
        self.scratch
    }
}

/// a laid out node that creates children, returned by [`Ui::layout`]
///
/// component functions should take [`Ui`] rather than [`Container`], see [`crate#identity`]
pub struct Container<'ui, C: Context, L: Layout<C>> {
    ui: Ui<'ui, C>,
    layout: PhantomData<L>,
}

impl<'ui, C: Context, L: Layout<C>> Container<'ui, C, L> {
    /// starts building a child node, identified by where `child` is called unless keyed
    #[inline]
    #[track_caller]
    pub fn child(&mut self) -> Child<'_, 'ui, C, L> {
        Child {
            parent: &mut self.ui,
            location: Location::caller(),
            key: None,
            item: BumpId::NONE,
            layout: PhantomData,
        }
    }

    /// insets this node's children while painted content keeps the full box
    #[inline]
    pub fn pad(self, padding: impl Into<Sides<C::Scalar>>) -> Self {
        let padding = padding.into();
        assert!(
            [padding.top, padding.right, padding.bottom, padding.left]
                .iter()
                .all(|side| *side >= C::Scalar::ZERO && side.is_finite()),
            "invalid padding"
        );
        self.ui.tree.aux_mut(self.ui.node).padding = padding;
        self
    }

    /// lays out a built child now and returns its current animated size under `bounds`
    ///
    /// the layout pass lays it out again with whatever bounds this node's layout gives it
    #[inline]
    pub fn layout_child(&mut self, child: Id, bounds: Constraints<C::Scalar>) -> Size<C::Scalar> {
        self.ui.layout_child_node(child, bounds)
    }
}

impl<'ui, C: Context, L: Layout<C>> core::ops::Deref for Container<'ui, C, L> {
    type Target = Ui<'ui, C>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.ui
    }
}

impl<C: Context, L: Layout<C>> core::ops::DerefMut for Container<'_, C, L> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.ui
    }
}

/// pending child node returned by [`Container::child`]
///
/// nothing is added to the tree until the child is finalized
#[must_use = "pending child is not added to the tree unless finalized"]
pub struct Child<'a, 'ui, C: Context, L: Layout<C>> {
    parent: &'a mut Ui<'ui, C>,
    location: &'static Location<'static>,
    key: Option<(Id, u64)>,
    item: BumpId,
    layout: PhantomData<L>,
}

impl<'a, C: Context, L: Layout<C>> Child<'a, '_, C, L> {
    /// keys this child in `scope` rather than identifying it by where it is built
    ///
    /// it keeps its state as its siblings change or it moves to another parent, as its key stays.
    /// [`Ui::resolve`] with the same scope and key returns its id before it is built
    #[inline]
    pub fn key(mut self, scope: Scope, key: impl Key) -> Self {
        self.key = Some((scope.0, key.value()));
        self
    }

    /// sets this child's layout item
    #[inline]
    pub fn item(mut self, item: L::Item) -> Self {
        self.item = self.parent.tree.bump.store(item);
        self
    }

    /// adds this child and returns its [`Ui`]
    #[inline(always)]
    pub fn ui(self) -> Ui<'a, C> {
        // always inlined so constant key and item fold into a direct spawn_site or spawn_keyed call
        let (node, old) = match self.key {
            Some((scope, key)) => self.parent.spawn_keyed(scope, key, self.location),
            None => self.parent.spawn_site(self.location),
        };
        if self.item.offset().is_some() {
            self.parent.tree.nodes[node.index()].item = self.item;
        }
        Ui::new(self.parent.tree, self.parent.context, self.parent.scratch, node, old)
    }

    /// see [`Ui::place`]
    #[inline]
    pub fn place<P: Place<C>>(self, target: Id, place: P) -> Ui<'a, C> {
        debug_assert!(self.item.offset().is_none(), "placed nodes do not use a layout item");
        self.ui().place(target, place)
    }

    /// see [`Ui::layout`]
    #[inline]
    pub fn layout<NL: Layout<C>>(self, layout: NL) -> Container<'a, C, NL> {
        self.ui().layout(layout)
    }

    /// see [`Ui::insert`]
    #[inline]
    pub fn insert(self, content: impl Content<C>) {
        self.ui().insert(content);
    }
}

/// another node referenced by id through [`Ui::node`], which may be built later
pub struct NodeRef<'ui, C: Context> {
    tree: &'ui mut Tree<C>,
    target: Id,
}

impl<C: Context> NodeRef<'_, C> {
    /// see [`Ui::id`]
    pub fn id(&self) -> Id {
        self.target
    }

    /// see [`Ui::area`]
    #[inline]
    pub fn area(&self) -> Option<Rect<C::Scalar>> {
        node_area(self.tree, self.target)
    }

    /// see [`Ui::interact`]
    #[inline]
    pub fn interact<K: Interact<C>>(&mut self, interaction: K) -> K::Response {
        let tree = &mut *self.tree;
        tree.interaction.interact::<C, K>(self.target, interaction, tree.time)
    }

    /// see [`Ui::animate`]
    #[inline]
    #[track_caller]
    pub fn animate(&mut self, target: f32, animation: impl Into<Animation>, options: AnimationOptions) -> f32 {
        animate_target(
            self.tree,
            self.target,
            target,
            animation.into(),
            options,
            Location::caller(),
        )
    }

    /// see [`Ui::animate_loop`]
    #[inline]
    #[track_caller]
    pub fn animate_loop(&mut self, tween: Tween) -> f32 {
        animate_loop_target(self.tree, self.target, tween, Location::caller())
    }

    /// see [`Ui::timer`]
    #[inline]
    #[track_caller]
    pub fn timer(&mut self, duration: Duration) -> Timer<'_> {
        timer_target(self.tree, self.target, duration, false, Location::caller())
    }

    /// see [`Ui::interval`]
    #[inline]
    #[track_caller]
    pub fn interval(&mut self, period: Duration) -> Timer<'_> {
        timer_target(self.tree, self.target, period, true, Location::caller())
    }

    /// see [`Ui::focus`]
    pub fn focus(&mut self) {
        self.tree.focus = FocusRequest::Focus(self.target);
    }

    /// see [`Ui::focused`]
    pub fn focused(&self) -> bool {
        self.tree.interaction.focused == Some(self.target)
    }
}

//
// internals
//

/// the node with `target`, if it was built before `node`
// keeps target and visual parent chains acyclic and ordered for single pass layout and paint
pub fn resolve_target<C: Context>(tree: &Tree<C>, node: NodeId, target: Id) -> Option<NodeId> {
    let target = tree.slots.node(target)?;
    (target.index() < node.index()).then_some(target)
}

impl<'ui, C: Context> Ui<'ui, C> {
    #[inline]
    pub(crate) fn new(
        tree: &'ui mut Tree<C>,
        context: &'ui mut C,
        scratch: &'ui ScratchBuffer,
        node: NodeId,
        old: u32,
    ) -> Self {
        Self {
            id: tree.nodes[node.index()].id,
            sites: tree.sites.len() as u32,
            // wraps to zero for a node new to this build, which has no children to try
            cursor: Cursor {
                old,
                next: old.wrapping_add(1),
            },
            tree,
            context,
            scratch,
            node,
            invariant: PhantomData,
        }
    }

    fn layout_child_node(&mut self, child: Id, bounds: Constraints<C::Scalar>) -> Size<C::Scalar> {
        let tree = &mut *self.tree;
        let child = tree.slots.node(child).expect("a laid out child must be built first");
        assert!(
            child != self.node && tree.nodes[child.index()].parent == self.node,
            "a laid out child must be a direct child"
        );
        assert!(
            tree.nodes[child.index()].place.index().is_none(),
            "measured widgets must stay in flow"
        );
        let bump = core::mem::take(&mut tree.bump);
        let size = layout::resolve(tree, &bump, self.scratch, self.context, child, bounds, false);
        tree.bump = bump;
        size
    }

    #[inline(never)]
    fn scope_at(&mut self, location: &'static Location<'static>) -> Scope {
        let tree = &mut *self.tree;
        let mut call = Call::new(self.id, location);
        let index = loop {
            match tree.scopes.binary_search_by_key(&call, |scope| scope.call) {
                Ok(index) if tree.slots.is_kept(tree.scopes[index].id) => call.repeat += 1,
                Ok(index) => break index,
                Err(index) => {
                    let id = tree.slots.alloc();
                    tree.scopes.insert(index, CallScope { call, id });
                    break index;
                }
            }
        };
        let id = tree.scopes[index].id;
        tree.slots.keep(id);
        Scope(id)
    }

    #[inline(never)]
    fn register_layout_kind(
        &mut self,
        type_id: TypeId,
        fit: fn(&mut LayoutCx<'_, C>, BumpId, Axis) -> Fit<C::Scalar>,
        distribute: fn(&mut LayoutCx<'_, C>, BumpId, Axis, C::Scalar),
    ) -> u16 {
        let tree = &mut *self.tree;
        let kind = tree
            .layout_kinds
            .iter()
            .position(|kind| kind.type_id == type_id)
            .unwrap_or_else(|| {
                tree.layout_kinds.push(LayoutKind {
                    type_id,
                    fit,
                    distribute,
                    default_item: BumpId::NONE,
                });
                tree.layout_kinds.len() - 1
            });
        u16::try_from(kind).expect("too many layout kinds")
    }
}

impl<C: Context> Drop for Ui<'_, C> {
    #[inline]
    fn drop(&mut self) {
        self.tree.nodes[self.node.index()].subtree_end = (self.tree.nodes.len() - 1) as u32;
        // sites nest like open nodes so this node's are always last
        self.tree.sites.truncate(self.sites as usize);
    }
}

#[inline]
fn node_area<C: Context>(tree: &Tree<C>, target: Id) -> Option<Rect<C::Scalar>> {
    let old = tree.slots.old(target)?;
    tree.old_placements.get(old).copied()
}

#[inline(never)]
fn animate_target<C: Context>(
    tree: &mut Tree<C>,
    target_id: Id,
    target: f32,
    animation: Animation,
    mut options: AnimationOptions,
    location: &'static Location<'static>,
) -> f32 {
    let call = Call::new(target_id, location);
    // cleared so stored options stay equal across frames and do not retarget
    let initial = options.initial.take().unwrap_or(target);
    let state = AnimationState::update(&mut tree.animations, call, initial);
    match &mut state.playback {
        Playback::Target(animator) => {
            animator
                .advance([target], [true], animation, options, tree.time, true)
                .0[0]
        }
        Playback::Loop { value, .. } => {
            let mut animator = Animator::new([*value], Animation::default());
            let value = animator
                .advance([target], [true], animation, options, tree.time, true)
                .0[0];
            state.playback = Playback::Target(animator);
            value
        }
    }
}

#[inline(never)]
fn animate_loop_target<C: Context>(
    tree: &mut Tree<C>,
    target_id: Id,
    mut tween: Tween,
    location: &'static Location<'static>,
) -> f32 {
    tween.duration = tween.duration.max(0.0);
    if tween.duration == 0.0 {
        return animate_target(
            tree,
            target_id,
            0.0,
            Animation::default(),
            AnimationOptions::default(),
            location,
        );
    }
    let call = Call::new(target_id, location);
    let state = AnimationState::update(&mut tree.animations, call, 0.0);
    let now = tree.time.as_secs_f64();
    let time = match state.playback {
        Playback::Loop {
            tween: previous, time, ..
        } if previous == tween => time,
        _ => now,
    };
    let progress = (now - time).max(0.0) as f32 / tween.duration;
    let value = tween.easing.sample(progress % 1.0).0;
    state.playback = Playback::Loop { tween, time, value };
    value
}

#[inline(never)]
fn timer_target<'a, C: Context>(
    tree: &'a mut Tree<C>,
    target_id: Id,
    period: Duration,
    repeat: bool,
    location: &'static Location<'static>,
) -> Timer<'a> {
    if repeat {
        assert!(!period.is_zero(), "an interval must be nonzero");
    }
    let call = Call::new(target_id, location);
    TimerState::update(&mut tree.timers, call, period, repeat, tree.time)
}

impl<C: Context> Ui<'_, C> {
    // children return their node and its match in the previous build, which fit in one register
    fn spawn_site(&mut self, location: &'static Location<'static>) -> (NodeId, u32) {
        // out of line so the usual match stays small
        #[cold]
        fn search(
            old_nodes: &[StoredNode],
            old_marks: &[Mark],
            cursor: Cursor,
            end: u32,
            location: &Location<'_>,
            ordinal: u32,
        ) -> Option<u32> {
            // scan past the cursor first so skipped siblings stay linear, then wrap around
            let mut index = if cursor.next <= end {
                old_nodes[cursor.next as usize].subtree_end + 1
            } else {
                end + 1
            };
            while index <= end {
                if old_marks[index as usize].is_site(location, ordinal) {
                    return Some(index);
                }
                index = old_nodes[index as usize].subtree_end + 1;
            }
            let mut index = cursor.old + 1;
            while index < cursor.next {
                if old_marks[index as usize].is_site(location, ordinal) {
                    return Some(index);
                }
                index = old_nodes[index as usize].subtree_end + 1;
            }
            None
        }

        let tree = &mut *self.tree;
        let start = self.sites as usize;
        let (site, ordinal, scan) = match tree.sites[start..]
            .iter()
            .rposition(|site| same_place(site.location, location))
        {
            Some(index) => {
                let site = &mut tree.sites[start + index];
                site.ordinal = site.ordinal.checked_add(1).expect("too many children from one place");
                (start + index, site.ordinal, site.scan)
            }
            None => {
                tree.sites.push(Site {
                    location,
                    ordinal: 0,
                    scan: true,
                });
                (tree.sites.len() - 1, 0, true)
            }
        };
        let mut found = None;
        if scan && self.cursor.old != Slots::NONE {
            let end = tree.old_nodes[self.cursor.old as usize].subtree_end;
            if self.cursor.next <= end && tree.old_marks[self.cursor.next as usize].is_site(location, ordinal) {
                found = Some(self.cursor.next);
            } else {
                found = search(&tree.old_nodes, &tree.old_marks, self.cursor, end, location, ordinal);
                tree.sites[site].scan = found.is_some();
            }
        }
        let (id, old) = match found {
            Some(index) => {
                let stored = &tree.old_nodes[index as usize];
                self.cursor.next = stored.subtree_end + 1;
                (stored.id, index)
            }
            None => (tree.slots.alloc(), Slots::NONE),
        };
        (tree.push_node(Some(self.node), id, Mark::Site(location, ordinal)), old)
    }

    fn spawn_keyed(&mut self, scope: Id, key: u64, location: &'static Location<'static>) -> (NodeId, u32) {
        let tree = &mut *self.tree;
        // a scope is kept by the build that made it, while one held from an older build names alone
        let keyed = tree.slots.is_kept(scope);
        let mut mark = if keyed { Mark::Key(scope.slot, key) } else { Mark::Named };
        let (mut id, mut old) = if keyed
            && self.cursor.old != Slots::NONE
            && self.cursor.next <= tree.old_nodes[self.cursor.old as usize].subtree_end
            && matches!(tree.old_marks[self.cursor.next as usize], Mark::Key(slot, other) if slot == scope.slot && other == key)
        {
            let index = self.cursor.next;
            let stored = &tree.old_nodes[index as usize];
            self.cursor.next = stored.subtree_end + 1;
            (stored.id, index)
        } else {
            let id = tree.slots.name(scope, key);
            let old = tree.slots.old(id).map_or(Slots::NONE, |node| node as u32);
            // a moved key among these siblings keeps the ones after it on the cursor
            if old != Slots::NONE && tree.old_nodes[old as usize].parent.index() as u32 == self.cursor.old {
                self.cursor.next = tree.old_nodes[old as usize].subtree_end + 1;
            }
            (id, old)
        };
        if tree.slots.claimed(id) {
            // the repeat is named alone so the next build finds the first holder
            self.context.duplicate_key(Scope(scope), key, location);
            id = tree.slots.alloc();
            old = Slots::NONE;
            mark = Mark::Named;
        }
        (tree.push_node(Some(self.node), id, mark), old)
    }
}
