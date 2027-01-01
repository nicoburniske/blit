use crate::*;

pub trait Layout<C: Context>: 'static {
    /// per child data interpreted by this layout
    /// children without explicit items share this type's default value
    type Item: Default + 'static;

    /// smallest and natural content extents along an axis
    fn measure(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis) -> Intrinsic<C::Scalar>;

    /// splits this node's final content extent and positions children along an axis
    fn distribute(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis, extent: C::Scalar);
}

/// overlaps children at the content origin
impl<C: Context> Layout<C> for () {
    type Item = ();

    fn measure(&self, cx: &mut LayoutCx<'_, C, ()>, axis: Axis) -> Intrinsic<C::Scalar> {
        let mut extent = Intrinsic::ZERO;
        for child in cx.children() {
            extent = extent.max(cx.intrinsic(child, axis));
        }
        extent
    }

    fn distribute(&self, cx: &mut LayoutCx<'_, C, ()>, _axis: Axis, extent: C::Scalar) {
        for child in cx.children() {
            cx.set_extent(child, extent);
            cx.set_offset(child, C::Scalar::ZERO);
        }
    }
}

/// positions a node outside its parent's flow
pub trait Place<C: Context>: 'static {
    /// returns this node's frame position
    fn place(&self, cx: &mut PlaceCx<'_, C>, target: Rect<C::Scalar>) -> Point<C::Scalar>;
}

/// places at the target's origin under unbounded constraints
impl<C: Context> Place<C> for () {
    fn place(&self, cx: &mut PlaceCx<'_, C>, target: Rect<C::Scalar>) -> Point<C::Scalar> {
        cx.layout(Constraints::new());
        Point::new(target.x, target.y)
    }
}

/// smallest and natural content extents
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Intrinsic<T> {
    /// smallest extent before content overflows
    pub min: T,
    /// extent the content wants
    pub natural: T,
}

impl<T> Intrinsic<T> {
    #[inline]
    pub const fn new(min: T, natural: T) -> Self {
        Self { min, natural }
    }

    #[inline]
    pub const fn exact(extent: T) -> Self
    where
        T: Copy,
    {
        Self {
            min: extent,
            natural: extent,
        }
    }

    #[inline]
    pub fn natural(natural: T) -> Self
    where
        T: Default,
    {
        Self {
            min: T::default(),
            natural,
        }
    }
}

impl<T: Copy> From<T> for Intrinsic<T> {
    #[inline]
    fn from(extent: T) -> Self {
        Self::exact(extent)
    }
}

impl<T: Scalar> core::ops::Add for Intrinsic<T> {
    type Output = Self;

    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self {
            min: self.min.endpoint(rhs.min),
            natural: self.natural.endpoint(rhs.natural),
        }
    }
}

impl<T: Scalar> core::ops::AddAssign for Intrinsic<T> {
    #[inline]
    fn add_assign(&mut self, rhs: Self) {
        self.min = self.min.endpoint(rhs.min);
        self.natural = self.natural.endpoint(rhs.natural);
    }
}

impl<T: Scalar> Intrinsic<T> {
    pub const ZERO: Self = Self {
        min: T::ZERO,
        natural: T::ZERO,
    };

    #[inline]
    pub fn max(self, other: Self) -> Self {
        Self {
            min: self.min.max(other.min),
            natural: self.natural.max(other.natural),
        }
    }

    #[inline]
    pub fn clamp(self, min: T, max: T) -> Self {
        Self {
            min: self.min.clamp(min, max),
            natural: self.natural.clamp(min, max),
        }
    }

    fn endpoint(self, offset: T) -> Self {
        Self {
            min: self.min.endpoint(offset),
            natural: self.natural.endpoint(offset),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    #[default]
    Vertical,
}

impl Axis {
    #[inline]
    pub const fn other(self) -> Self {
        match self {
            Self::Horizontal => Self::Vertical,
            Self::Vertical => Self::Horizontal,
        }
    }

    #[inline]
    pub fn extent<T: Copy>(self, size: Size<T>) -> T {
        match self {
            Self::Horizontal => size.width,
            Self::Vertical => size.height,
        }
    }

    #[inline]
    pub fn set_extent<T>(self, size: &mut Size<T>, extent: T) {
        match self {
            Self::Horizontal => size.width = extent,
            Self::Vertical => size.height = extent,
        }
    }
}

#[repr(transparent)]
pub struct LayoutCx<'a, C: Context, I = ()> {
    inner: LayoutCxInner<'a, C>,
    item: PhantomData<fn() -> I>,
}

impl<'a, C: Context, I: 'static> LayoutCx<'a, C, I> {
    pub fn context(&self) -> &C {
        self.inner.context
    }

    pub fn context_mut(&mut self) -> &mut C {
        self.inner.context
    }

    pub fn platform(&self) -> &C::Platform {
        self.inner.context.platform()
    }

    pub fn platform_mut(&mut self) -> &mut C::Platform {
        self.inner.context.platform_mut()
    }

    pub fn node(&self) -> NodeId {
        self.inner.node
    }

    pub fn size(&self, child: NodeId) -> Size<C::Scalar> {
        self.inner.placements[child.index()].size()
    }

    /// intrinsic extent of `child` along `axis` from [`Ui::intrinsic`], [`Ui::measure`], and its [`Layout`]
    ///
    /// already clamped to [`Self::constraints`]
    #[inline]
    pub fn intrinsic(&self, child: NodeId, axis: Axis) -> Intrinsic<C::Scalar> {
        axis.extent(self.inner.intrinsics[child.index() - self.inner.root.index()])
    }

    #[inline]
    pub fn children(&self) -> Children<'a> {
        Children {
            nodes: &self.inner.tree.nodes[..=self.inner.tree.nodes[self.inner.node.index()].subtree_end as usize],
            next: NodeId::new(self.inner.node.index() + 1),
        }
    }

    #[inline]
    pub fn item(&self, child: NodeId) -> &'a I {
        let stored = &self.inner.tree.nodes[child.index()];
        // other nodes may store items of another type
        assert_eq!(stored.parent, self.inner.node, "layout items belong to direct children");
        let id = stored.item;
        self.inner.bump.load(if id.offset().is_some() {
            id
        } else {
            self.inner.default_item
        })
    }

    /// `(min, max)` constraints for `child` along `axis` from [`Ui::constrain`], accounting for size motions
    #[inline]
    pub fn constraints(&self, child: NodeId, axis: Axis) -> (C::Scalar, C::Scalar) {
        self.inner
            .constraints(child, axis)
            .unwrap_or((C::Scalar::ZERO, C::Scalar::UNBOUNDED))
    }

    /// this node's inner extent on the other axis
    ///
    /// in measure(Y) this is the final inner width. in measure(X) this returns the own height constraint
    /// when bounded (else unbounded) on round 0 and triggers a relayout round with settled heights
    pub fn across(&mut self) -> C::Scalar {
        self.inner.across()
    }

    #[inline]
    pub fn set_extent(&mut self, child: NodeId, extent: C::Scalar) -> C::Scalar {
        self.inner.set_extent(child, extent)
    }

    #[inline]
    pub fn set_offset(&mut self, child: NodeId, offset: C::Scalar) {
        self.inner.set_offset(child, offset);
    }

    pub fn request_frame(&mut self) {
        *self.inner.frame_requested = true;
    }

    pub fn set_child_z_index(&mut self, child: NodeId, z_index: i16) {
        self.inner.set_child_z_index(child, z_index);
    }

    pub fn scratch(&self) -> &'a ScratchBuffer {
        self.inner.scratch
    }
}

/// resolves an out of flow node after all flow layout
pub struct PlaceCx<'a, C: Context> {
    tree: &'a Tree<C>,
    bump: &'a BumpArena,
    scratch: &'a ScratchBuffer,
    placements: &'a mut [Rect<C::Scalar>],
    z_indices: &'a mut Vec<i16>,
    has_custom_order: &'a mut bool,
    context: &'a mut C,
    frame_requested: &'a mut bool,
    animated: &'a [MotionProps],
    node: NodeId,
}

impl<C: Context> PlaceCx<'_, C> {
    pub fn context(&self) -> &C {
        self.context
    }

    pub fn context_mut(&mut self) -> &mut C {
        self.context
    }

    pub fn platform(&self) -> &C::Platform {
        self.context.platform()
    }

    pub fn platform_mut(&mut self) -> &mut C::Platform {
        self.context.platform_mut()
    }

    pub fn node(&self) -> NodeId {
        self.node
    }

    /// the visual parent's area in frame coordinates
    pub fn parent(&self) -> Rect<C::Scalar> {
        let visual = visual_parent(&self.tree.aux, &self.tree.nodes[self.node.index()]);
        frame_rect(self.tree, self.placements, visual)
    }

    /// another node's area in frame coordinates if already laid out
    pub fn area(&self, id: Id) -> Option<Rect<C::Scalar>> {
        let node = self.tree.slots.node(id)?;
        let scope = self.tree.nodes[node.index()].place_scope;
        (scope.index() < self.node.index()).then(|| frame_rect(self.tree, self.placements, node))
    }

    pub fn screen(&self) -> Rect<C::Scalar> {
        self.tree.screen
    }

    /// lays out this node and returns its current size
    pub fn layout(&mut self, bounds: Constraints<C::Scalar>) -> Size<C::Scalar> {
        solve_subtree(
            self.tree,
            self.bump,
            self.scratch,
            self.placements,
            self.z_indices,
            self.has_custom_order,
            self.context,
            self.frame_requested,
            self.animated,
            self.node,
            bounds,
        )
    }

    pub fn request_frame(&mut self) {
        *self.frame_requested = true;
    }
}

/// flow children of a node in build order, skipping nodes positioned with [`Place`]
#[derive(Clone, Copy)]
pub struct Children<'a> {
    nodes: &'a [StoredNode],
    next: NodeId,
}

impl Iterator for Children<'_> {
    type Item = NodeId;

    #[inline]
    fn next(&mut self) -> Option<NodeId> {
        while self.next.index() < self.nodes.len() {
            let node = self.next;
            let stored = &self.nodes[node.index()];
            self.next = NodeId::new(stored.subtree_end as usize + 1);
            if stored.place.index().is_none() {
                return Some(node);
            }
        }
        None
    }
}

//
// internals
//

struct LayoutCxInner<'a, C: Context> {
    tree: &'a Tree<C>,
    bump: &'a BumpArena,
    scratch: &'a ScratchBuffer,
    placements: &'a mut [Rect<C::Scalar>],
    z_indices: &'a mut Vec<i16>,
    has_custom_order: &'a mut bool,
    intrinsics: &'a mut [Size<Intrinsic<C::Scalar>>],
    context: &'a mut C,
    frame_requested: &'a mut bool,
    // size channels a motion animates, by node index
    animated: &'a [MotionProps],
    root: NodeId,
    node: NodeId,
    axis: Axis,
    across: C::Scalar,
    round: u8,
    relayout: bool,
    squeezed: bool,
    content_origin: Point<C::Scalar>,
    default_item: BumpId,
}

impl<'a, C: Context> LayoutCxInner<'a, C> {
    fn as_cx<J>(&mut self) -> &mut LayoutCx<'a, C, J> {
        // safety: LayoutCx is repr(transparent) over LayoutCxInner
        unsafe { &mut *core::ptr::from_mut(self).cast::<LayoutCx<'a, C, J>>() }
    }

    #[inline(always)] // inline into large layout distribute loops
    fn constraints(&self, child: NodeId, axis: Axis) -> Option<(C::Scalar, C::Scalar)> {
        if let Some(fixed) = self.size_override(child, axis) {
            return Some((fixed, fixed));
        }
        let constraints = self.tree.aux[self.tree.nodes[child.index()].aux.index()?].constraints;
        Some((axis.extent(constraints.min), axis.extent(constraints.max)))
    }

    fn across(&mut self) -> C::Scalar {
        if self.axis == Axis::Vertical {
            return self.across;
        }
        let pad = self.padding(self.node).size().height;
        if self.round > 0 {
            return (self.placements[self.node.index()].height - pad).max(C::Scalar::ZERO);
        }
        self.relayout = true;
        match self.constraints(self.node, Axis::Vertical) {
            Some((_, max)) if max.is_finite() => (max - pad).max(C::Scalar::ZERO),
            _ => C::Scalar::UNBOUNDED,
        }
    }

    #[inline]
    fn set_extent(&mut self, child: NodeId, extent: C::Scalar) -> C::Scalar {
        let extent = extent.max(C::Scalar::ZERO);
        let clamped = self
            .constraints(child, self.axis)
            .map_or(extent, |(min, max)| extent.clamp(min, max));
        let area = &mut self.placements[child.index()];
        match self.axis {
            Axis::Horizontal => {
                area.width = clamped;
                if clamped < self.intrinsics[child.index() - self.root.index()].width.natural {
                    self.squeezed = true;
                }
            }
            Axis::Vertical => area.height = clamped,
        }
        clamped
    }

    #[inline]
    fn set_offset(&mut self, child: NodeId, offset: C::Scalar) {
        let area = &mut self.placements[child.index()];
        match self.axis {
            Axis::Horizontal => area.x = offset.endpoint(self.content_origin.x),
            Axis::Vertical => area.y = offset.endpoint(self.content_origin.y),
        }
    }

    fn set_child_z_index(&mut self, child: NodeId, z_index: i16) {
        if z_index != 0 {
            *self.has_custom_order = true;
        } else if self.z_indices.is_empty() {
            return;
        }
        let index = child.index();
        if self.z_indices.len() <= index {
            self.z_indices.resize(index + 1, 0);
        }
        self.z_indices[index] = z_index;
    }

    fn distribute_axis(&mut self, axis: Axis, containers: &[u32], start: usize, bounds: Constraints<C::Scalar>) {
        let root_extent = axis
            .extent(self.intrinsics[0])
            .natural
            .clamp(axis.extent(bounds.min), axis.extent(bounds.max));
        match axis {
            Axis::Horizontal => {
                self.placements[start].width = root_extent;
                if root_extent < self.intrinsics[0].width.natural {
                    self.squeezed = true;
                }
            }
            Axis::Vertical => self.placements[start].height = root_extent,
        }
        // containers are collected in reverse pre-order, so iterating in reverse visits parents first
        for &index in containers.iter().rev() {
            let index = index as usize;
            let stored = &self.tree.nodes[index];
            let node = NodeId::new(index);
            let padding = self.padding(node);
            let pad = padding.size();
            let size = self.placements[index].size();
            let inner_w = (size.width - pad.width).max(C::Scalar::ZERO);
            let inner = (axis.extent(size) - axis.extent(pad)).max(C::Scalar::ZERO);
            let kind = &self.tree.layout_kinds[stored.layout_kind as usize];
            self.node = node;
            self.axis = axis;
            self.across = inner_w;
            self.content_origin = Point::new(padding.left.min(size.width), padding.top.min(size.height));
            self.default_item = kind.default_item;
            (kind.distribute)(self.as_cx(), stored.layout, axis, inner);
        }
    }

    fn measure_layout(&mut self, node: NodeId, axis: Axis, across: C::Scalar) -> Intrinsic<C::Scalar> {
        let stored = &self.tree.nodes[node.index()];
        let kind = &self.tree.layout_kinds[stored.layout_kind as usize];
        self.node = node;
        self.axis = axis;
        self.across = across;
        self.default_item = kind.default_item;
        let intrinsic = (kind.measure)(self.as_cx(), stored.layout, axis);
        Intrinsic {
            min: intrinsic.min.min(intrinsic.natural),
            natural: intrinsic.natural,
        }
    }

    fn measure_content(&mut self, node: NodeId, constraints: Constraints<C::Scalar>) -> Size<Intrinsic<C::Scalar>> {
        if constraints.min == constraints.max {
            return Size::new(
                Intrinsic::exact(constraints.min.width),
                Intrinsic::exact(constraints.min.height),
            );
        }
        let mut measure = self.tree.nodes[node.index()].first_measure;
        let mut intrinsic = Intrinsic::exact(Size::ZERO);
        while let Some(index) = measure.index() {
            let next_intrinsic = match self.tree.measures[index] {
                StoredMeasure::Static { intrinsic, next } => {
                    measure = next;
                    intrinsic
                }
                StoredMeasure::Dynamic { run, bump_id, next } => {
                    // out of line so static intrinsics stay tight in the layout loop
                    #[inline(never)]
                    fn run_dynamic<C: Context>(
                        cx: &mut LayoutCxInner<'_, C>,
                        run: fn(&BumpArena, BumpId, &mut C, Size<Option<C::Scalar>>) -> Intrinsic<Size<C::Scalar>>,
                        bump_id: BumpId,
                        max: Size<C::Scalar>,
                    ) -> Intrinsic<Size<C::Scalar>> {
                        let max = Size::new(
                            max.width.is_finite().then_some(max.width),
                            max.height.is_finite().then_some(max.height),
                        );
                        normalize_intrinsic(run(cx.bump, bump_id, cx.context, max))
                    }
                    measure = next;
                    run_dynamic(self, run, bump_id, constraints.max)
                }
            };
            intrinsic.min = intrinsic.min.max(next_intrinsic.min);
            intrinsic.natural = intrinsic.natural.max(next_intrinsic.natural);
        }
        Size::new(
            Intrinsic::new(intrinsic.min.width, intrinsic.natural.width),
            Intrinsic::new(intrinsic.min.height, intrinsic.natural.height),
        )
    }

    #[inline]
    fn size_override(&self, node: NodeId, axis: Axis) -> Option<C::Scalar> {
        let &props = self.animated.get(node.index())?;
        let flag = match axis {
            Axis::Horizontal => MotionProps::WIDTH,
            Axis::Vertical => MotionProps::HEIGHT,
        };
        props
            .intersects(flag)
            .then(|| axis.extent(self.placements[node.index()].size()))
    }

    #[inline]
    fn padding(&self, node: NodeId) -> Sides<C::Scalar> {
        self.tree.nodes[node.index()]
            .aux
            .index()
            .map_or(Sides::all(C::Scalar::ZERO), |index| self.tree.aux[index].padding)
    }
}

/// resolves layout motion against a subtree's target layout
///
/// - layout first establishes final areas
/// - size animation updates placements and replays layout
/// - position animation applies after layout without replay
pub fn resolve<C: Context>(
    tree: &mut Tree<C>,
    bump: &BumpArena,
    scratch: &ScratchBuffer,
    context: &mut C,
    root: NodeId,
    bounds: Constraints<C::Scalar>,
    commit: bool,
) -> Size<C::Scalar> {
    // placements start here rather than with each node as building never reads them
    tree.placements.resize(tree.nodes.len(), Rect::default());
    let mut size = arrange(tree, bump, scratch, context, root, bounds, &[]);
    if tree.node_motions.is_empty() {
        return size;
    }
    let start = root.index();
    let end = tree.nodes[start].subtree_end as usize + 1;
    let nodes = &tree.nodes[..end];
    // size channels by node index, taken once a motion animates a size
    let mut sizes = None;
    let mut positions = (!commit && start == 0).then(|| scratch.alloc(tree.node_motions.len()));
    let mut index = start;
    while index < end {
        let stored = &nodes[index];
        if start != 0 && stored.place.index().is_some() {
            index = stored.subtree_end as usize + 1;
            continue;
        }
        index += 1;
        let Some(record) = stored.aux.index().and_then(|aux| tree.aux[aux].motion.index()) else {
            continue;
        };
        let NodeMotion {
            node,
            motion: mut config,
        } = tree.node_motions[record];
        if start != 0 && !config.properties.intersects(MotionProps::SIZE) {
            continue;
        }
        let id = stored.id;
        if stored.parent == node {
            config.properties &= MotionProps::POSITION;
        }
        let found = tree.motions.binary_search_by_key(&id, |state| state.id);
        let mut copy = match found {
            Ok(index) if !commit => tree.motions[index].clone(),
            _ => MotionState::new(id, node),
        };
        let state = match found {
            Ok(index) if commit => &mut tree.motions[index],
            _ => &mut copy,
        };
        let (values, animated) = state.advance(tree.placements[node.index()], config, tree.time, tree.resized);
        if commit {
            state.node = node;
            state.properties = config.properties;
            state.seen = true;
        }
        let properties = animated & MotionProps::SIZE;
        if !properties.is_empty() {
            let sizes = sizes.get_or_insert_with(|| {
                let mut sizes = scratch.alloc(end);
                sizes.resize(end, MotionProps::NONE);
                sizes
            });
            let area = &mut tree.placements[node.index()];
            if properties.intersects(MotionProps::WIDTH) {
                area.width = values[2];
            }
            if properties.intersects(MotionProps::HEIGHT) {
                area.height = values[3];
            }
            sizes[node.index()] = properties;
        }
        if let Some(positions) = &mut positions
            && config.properties.intersects(MotionProps::POSITION)
        {
            positions.push((node, config.properties, values[0], values[1]));
        }
        if let Err(index) = found
            && commit
        {
            tree.motions.insert(index, copy);
        }
    }
    if let Some(sizes) = &sizes {
        size = arrange(tree, bump, scratch, context, root, bounds, sizes);
    }
    // settled position channels still override reflow from animated sizes
    if commit {
        for state in tree.motions.iter().filter(|state| state.seen) {
            let area = &mut tree.placements[state.node.index()];
            if state.properties.intersects(MotionProps::X) {
                area.x = state.animator.values[0];
            }
            if state.properties.intersects(MotionProps::Y) {
                area.y = state.animator.values[1];
            }
        }
    }
    if let Some(positions) = &positions {
        for &(node, properties, x, y) in positions.iter() {
            let area = &mut tree.placements[node.index()];
            if properties.intersects(MotionProps::X) {
                area.x = x;
            }
            if properties.intersects(MotionProps::Y) {
                area.y = y;
            }
        }
    }
    size
}

/// offsets each area by its target
pub fn position<C: Context>(tree: &mut Tree<C>) {
    let count = tree.nodes.len();
    if tree.node_motions.is_empty() {
        let placements = &mut tree.placements[..count];
        for index in 1..count {
            let reference = placements[tree.nodes[index].target.index()];
            let area = &mut placements[index];
            area.x += reference.x;
            area.y += reference.y;
        }
        return;
    }
    for index in 1..count {
        let stored = &tree.nodes[index];
        let id = stored.id;
        let target = stored.target;
        let aux = stored.aux;
        let reference = tree.placements[target.index()];
        let area = &mut tree.placements[index];
        area.x += reference.x;
        area.y += reference.y;
        let Some(record) = aux.index().and_then(|aux| tree.aux[aux].motion.index()) else {
            continue;
        };
        let motion = tree.node_motions[record].motion;
        // a node that changes reference continues from where it was on screen and its subtree follows
        let reparented = (!motion.animation.is_instant())
            .then(|| tree.slots.old(id))
            .flatten()
            .filter(|&old| tree.old_nodes[tree.old_nodes[old].target.index()].id != tree.nodes[target.index()].id);
        if reparented.is_none() && motion.lift.is_none() {
            continue;
        }
        let Ok(state) = tree.motions.binary_search_by_key(&id, |state| state.id) else {
            continue;
        };
        if let Some(old) = reparented {
            tree.motions[state].flying = true;
            let animator = &mut tree.motions[state].animator;
            let start = tree.old_placements[old];
            let area = &mut tree.placements[index];
            if motion.properties.intersects(MotionProps::X) && area.x != start.x {
                animator.displace(0, area.x.delta(start.x), tree.time);
                area.x = start.x;
            }
            if motion.properties.intersects(MotionProps::Y) && area.y != start.y {
                animator.displace(1, area.y.delta(start.y), tree.time);
                area.y = start.y;
            }
        }
        let motion_state = &mut tree.motions[state];
        motion_state.flying &= motion_state.is_active();
        // a lifted node paints above everything under its lift target while it flies to a new reference
        let node = NodeId::new(index);
        if motion_state.flying
            && let Some(lift) = motion.lift
            && let Some(parent) = ui::resolve_target(tree, node, lift)
        {
            tree.aux_mut(node).visual_parent = parent;
            tree.set_z_index(node, i16::MAX);
        }
    }
}

pub fn measure<C: Context, L: Layout<C>>(cx: &mut LayoutCx<'_, C>, id: BumpId, axis: Axis) -> Intrinsic<C::Scalar> {
    let layout = cx.inner.bump.load::<L>(id);
    layout.measure(cx.inner.as_cx(), axis)
}

pub fn distribute<C: Context, L: Layout<C>>(cx: &mut LayoutCx<'_, C>, id: BumpId, axis: Axis, extent: C::Scalar) {
    let layout = cx.inner.bump.load::<L>(id);
    layout.distribute(cx.inner.as_cx(), axis, extent);
}

pub fn place<C: Context, P: Place<C>>(
    cx: &mut PlaceCx<'_, C>,
    id: BumpId,
    target: Rect<C::Scalar>,
) -> Point<C::Scalar> {
    let bump = cx.bump;
    bump.load::<P>(id).place(cx, target)
}

pub fn normalize_intrinsic<T: Scalar>(intrinsic: Intrinsic<Size<T>>) -> Intrinsic<Size<T>> {
    assert!(
        intrinsic.min.width.is_finite()
            && intrinsic.min.height.is_finite()
            && intrinsic.natural.width.is_finite()
            && intrinsic.natural.height.is_finite(),
        "invalid intrinsic size"
    );
    let natural = Size::new(
        intrinsic.natural.width.max(T::ZERO),
        intrinsic.natural.height.max(T::ZERO),
    );
    let min = Size::new(
        intrinsic.min.width.max(T::ZERO).min(natural.width),
        intrinsic.min.height.max(T::ZERO).min(natural.height),
    );
    Intrinsic::new(min, natural)
}

fn arrange<C: Context>(
    tree: &mut Tree<C>,
    bump: &BumpArena,
    scratch: &ScratchBuffer,
    context: &mut C,
    node: NodeId,
    bounds: Constraints<C::Scalar>,
    animated: &[MotionProps],
) -> Size<C::Scalar> {
    let mut placements = core::mem::take(&mut tree.placements);
    let mut z_indices = core::mem::take(&mut tree.z_indices);
    let mut has_custom_order = tree.has_custom_order;
    let mut requested = tree.frame_requested;
    let size = solve_subtree(
        tree,
        bump,
        scratch,
        &mut placements,
        &mut z_indices,
        &mut has_custom_order,
        context,
        &mut requested,
        animated,
        node,
        bounds,
    );
    if node.index() == 0 && !tree.places.is_empty() {
        for index in 1..tree.nodes.len() {
            let stored = &tree.nodes[index];
            let Some(place) = stored.place.index() else {
                continue;
            };
            let place = tree.places[place];
            // earlier areas are resolved and relative to their targets
            let target = frame_rect(tree, &placements, stored.target);
            let mut place_cx = PlaceCx {
                tree,
                bump,
                scratch,
                placements: &mut placements,
                z_indices: &mut z_indices,
                has_custom_order: &mut has_custom_order,
                context,
                frame_requested: &mut requested,
                animated,
                node: NodeId::new(index),
            };
            let position = (place.run)(&mut place_cx, place.bump_id, target);
            let area = &mut placements[index];
            area.x = position.x - target.x;
            area.y = position.y - target.y;
        }
    }
    tree.placements = placements;
    tree.z_indices = z_indices;
    tree.has_custom_order = has_custom_order;
    tree.frame_requested = requested;
    size
}

#[allow(clippy::too_many_arguments)]
fn solve_subtree<C: Context>(
    tree: &Tree<C>,
    bump: &BumpArena,
    scratch: &ScratchBuffer,
    placements: &mut [Rect<C::Scalar>],
    z_indices: &mut Vec<i16>,
    has_custom_order: &mut bool,
    context: &mut C,
    frame_requested: &mut bool,
    animated: &[MotionProps],
    root: NodeId,
    mut bounds: Constraints<C::Scalar>,
) -> Size<C::Scalar> {
    geometry::validate_constraints(bounds);
    let start = root.index();
    let end = tree.nodes[start].subtree_end as usize + 1;
    let len = end - start;
    let root_scope = tree.nodes[start].place_scope;

    let mut intrinsics = scratch.alloc(len);
    intrinsics.resize(len, Size::new(Intrinsic::ZERO, Intrinsic::ZERO));
    let mut containers = scratch.alloc(0);
    let mut cx = LayoutCxInner {
        tree,
        bump,
        scratch,
        placements,
        z_indices,
        has_custom_order,
        intrinsics: &mut intrinsics,
        context,
        frame_requested,
        animated,
        root,
        node: root,
        axis: Axis::Horizontal,
        across: C::Scalar::ZERO,
        round: 0,
        relayout: false,
        squeezed: false,
        content_origin: Point::ZERO,
        default_item: BumpId::NONE,
    };

    if let Some(index) = tree.nodes[start].aux.index() {
        let constraints = tree.aux[index].constraints;
        bounds = Constraints {
            min: constraints.constrain(bounds.min),
            max: constraints.constrain(bounds.max),
        };
    }
    if let Some(width) = cx.size_override(root, Axis::Horizontal) {
        bounds = bounds.width(width);
    }
    if let Some(height) = cx.size_override(root, Axis::Vertical) {
        bounds = bounds.height(height);
    }

    let clamp_intrinsic = |cx: &LayoutCxInner<'_, C>,
                           node: NodeId,
                           intrinsic: Intrinsic<C::Scalar>,
                           aux: Option<&Aux<C::Scalar>>,
                           axis: Axis| {
        let Some((min, max)) = cx.constraints(node, axis) else {
            return intrinsic;
        };
        let intrinsic = match aux {
            Some(aux) if aux.clip.is_some() => {
                let pad = axis.extent(aux.padding.size());
                Intrinsic::new(pad.min(intrinsic.min), intrinsic.natural)
            }
            _ => intrinsic,
        };
        intrinsic.clamp(min, max)
    };

    loop {
        cx.squeezed = false;
        // 1. measure x (reverse)
        for index in (start..end).rev() {
            let stored = &tree.nodes[index];
            if stored.place_scope != root_scope {
                continue;
            }
            let node = NodeId::new(index);
            let local = index - start;
            let has_layout = stored.layout.offset().is_some();
            if has_layout && cx.round == 0 {
                containers.push(index as u32);
            }
            let aux = stored.aux.index().map(|index| &tree.aux[index]);
            let mut intrinsic_x = Intrinsic::ZERO;
            let mut leaf_h = Intrinsic::ZERO;
            if stored.first_measure.index().is_some() {
                let mut constraints = aux.map_or(Constraints::new(), |aux| aux.constraints);
                if let Some(width) = cx.size_override(node, Axis::Horizontal) {
                    constraints = constraints.width(width);
                }
                if let Some(height) = cx.size_override(node, Axis::Vertical) {
                    constraints = constraints.height(height);
                }
                let measured = cx.measure_content(node, constraints);
                intrinsic_x = measured.width;
                leaf_h = measured.height;
            }
            if has_layout {
                cx.intrinsics[local].width = if let Some((min, max)) = cx.constraints(node, Axis::Horizontal)
                    && min == max
                {
                    Intrinsic::exact(min)
                } else {
                    let content_x = cx.measure_layout(node, Axis::Horizontal, C::Scalar::ZERO);
                    let pad_w = aux.map_or(C::Scalar::ZERO, |aux| aux.padding.size().width);
                    clamp_intrinsic(
                        &cx,
                        node,
                        intrinsic_x.max(content_x.endpoint(pad_w)),
                        aux,
                        Axis::Horizontal,
                    )
                };
                if cx.round == 0 {
                    cx.intrinsics[local].height = clamp_intrinsic(&cx, node, leaf_h, aux, Axis::Vertical);
                }
            } else {
                cx.intrinsics[local].width = clamp_intrinsic(&cx, node, intrinsic_x, aux, Axis::Horizontal);
                if cx.round == 0 || !stored.first_measure.is_dynamic() {
                    cx.intrinsics[local].height = clamp_intrinsic(&cx, node, leaf_h, aux, Axis::Vertical);
                }
            }
        }

        // 2. distribute x (forward)
        cx.distribute_axis(Axis::Horizontal, &containers, start, bounds);

        // 3. measure y (reverse)
        if cx.squeezed || cx.round > 0 {
            for index in (start..end).rev() {
                let stored = &tree.nodes[index];
                if stored.place_scope != root_scope {
                    continue;
                }
                let has_layout = stored.layout.offset().is_some();
                if !has_layout && !stored.first_measure.is_dynamic() {
                    continue;
                }
                let node = NodeId::new(index);
                let local = index - start;
                let (min, max) = cx
                    .constraints(node, Axis::Vertical)
                    .unwrap_or((C::Scalar::ZERO, C::Scalar::UNBOUNDED));
                if min == max {
                    cx.intrinsics[local].height = Intrinsic::exact(min);
                    continue;
                }
                let aux = stored.aux.index().map(|index| &tree.aux[index]);
                let assigned_w = cx.placements[index].width;
                let mut intrinsic_y = Intrinsic::ZERO;
                if stored.first_measure.index().is_some() {
                    let squeezed = stored.first_measure.is_dynamic() && assigned_w < cx.intrinsics[local].width.natural;
                    intrinsic_y = if squeezed || cx.round > 0 {
                        let (min_w, max_w) = if squeezed {
                            (assigned_w, assigned_w)
                        } else {
                            cx.constraints(node, Axis::Horizontal)
                                .unwrap_or((C::Scalar::ZERO, C::Scalar::UNBOUNDED))
                        };
                        let constraints = Constraints {
                            min: Size::new(min_w, min),
                            max: Size::new(max_w, max),
                        };
                        cx.measure_content(node, constraints).height
                    } else {
                        cx.intrinsics[local].height
                    };
                }
                if has_layout {
                    let pad = aux.map_or(Size::ZERO, |aux| aux.padding.size());
                    let inner_w = (assigned_w - pad.width).max(C::Scalar::ZERO);
                    intrinsic_y =
                        intrinsic_y.max(cx.measure_layout(node, Axis::Vertical, inner_w).endpoint(pad.height));
                }
                cx.intrinsics[local].height = clamp_intrinsic(&cx, node, intrinsic_y, aux, Axis::Vertical);
            }
        } else {
            for &index in containers.iter() {
                let index = index as usize;
                let stored = &tree.nodes[index];
                let node = NodeId::new(index);
                let local = index - start;
                let aux = stored.aux.index().map(|index| &tree.aux[index]);
                if let Some((min, max)) = cx.constraints(node, Axis::Vertical)
                    && min == max
                {
                    cx.intrinsics[local].height = Intrinsic::exact(min);
                    continue;
                }
                let pad = aux.map_or(Size::ZERO, |aux| aux.padding.size());
                let inner_w = (cx.placements[index].width - pad.width).max(C::Scalar::ZERO);
                let content_y = cx.measure_layout(node, Axis::Vertical, inner_w);
                let mut intrinsic_y = content_y.endpoint(pad.height);
                if stored.first_measure.index().is_some() {
                    intrinsic_y = intrinsic_y.max(cx.intrinsics[local].height);
                }
                cx.intrinsics[local].height = clamp_intrinsic(&cx, node, intrinsic_y, aux, Axis::Vertical);
            }
        }

        // 4. distribute y (forward)
        cx.distribute_axis(Axis::Vertical, &containers, start, bounds);
        if !cx.relayout || cx.round >= 1 {
            break;
        }
        cx.relayout = false;
        cx.round += 1;
    }

    cx.placements[start].size()
}

fn frame_rect<C: Context>(tree: &Tree<C>, placements: &[Rect<C::Scalar>], start: NodeId) -> Rect<C::Scalar> {
    let mut reference = start;
    let mut origin = Point::ZERO;
    loop {
        let area = placements[reference.index()];
        origin = Point::new(origin.x + area.x, origin.y + area.y);
        let next = tree.nodes[reference.index()].target;
        if next == reference {
            break;
        }
        debug_assert!(next.index() < reference.index());
        reference = next;
    }
    let size = placements[start.index()].size();
    Rect::new(origin.x, origin.y, size.width, size.height)
}
