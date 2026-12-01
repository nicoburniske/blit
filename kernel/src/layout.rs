use crate::*;

pub trait Layout<C: Context>: 'static {
    /// per child data interpreted by this layout
    /// children without explicit items share this type's default value
    type Item: Default + 'static;

    /// natural content extent along an axis from the children's natural extents
    fn fit(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis) -> C::Scalar;

    /// splits this node's final content extent and positions children along an axis
    fn distribute(&self, cx: &mut LayoutCx<'_, C, Self::Item>, axis: Axis, extent: C::Scalar);
}

/// overlaps children at the content origin
impl<C: Context> Layout<C> for () {
    type Item = ();

    fn fit(&self, cx: &mut LayoutCx<'_, C, ()>, axis: Axis) -> C::Scalar {
        let mut extent = C::Scalar::ZERO;
        for child in cx.children() {
            extent = extent.max(cx.fit(child, axis));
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
        cx.resolve(Constraints::loose(Size::uniform(C::Scalar::UNBOUNDED)));
        Point::new(target.x, target.y)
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

#[repr(C)]
pub struct LayoutCx<'a, C: Context, I = ()> {
    kernel: &'a Kernel<C>,
    bump: &'a BumpArena,
    placements: &'a mut [Rect<C::Scalar>],
    z_indices: &'a mut Vec<i16>,
    has_custom_order: &'a mut bool,
    fits: &'a mut [Size<C::Scalar>],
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
    item: PhantomData<fn() -> I>,
}

impl<'a, C: Context, I: 'static> LayoutCx<'a, C, I> {
    pub fn node(&self) -> NodeId {
        self.node
    }

    pub fn size(&self, child: NodeId) -> Size<C::Scalar> {
        self.placements[child.index()].size()
    }

    #[inline]
    pub fn fit(&self, child: NodeId, axis: Axis) -> C::Scalar {
        axis.extent(self.fits[child.index() - self.root.index()])
    }

    #[inline]
    pub fn children(&self) -> Children<'a> {
        Children {
            nodes: &self.kernel.nodes[..=self.kernel.nodes[self.node.index()].subtree_end as usize],
            next: NodeId::new(self.node.index() + 1),
        }
    }

    #[inline]
    pub fn item(&self, child: NodeId) -> &'a I {
        let stored = &self.kernel.nodes[child.index()];
        // other nodes may store items of another type
        assert_eq!(stored.parent, self.node, "layout items belong to direct children");
        let id = stored.item;
        self.bump
            .load(if id.offset().is_some() { id } else { self.default_item })
    }

    /// the extent a child resolves to regardless of bounds from motion or exact limits
    #[inline(always)]
    pub fn fixed_extent(&self, child: NodeId, axis: Axis) -> Option<C::Scalar> {
        self.as_unit().fixed_extent_inner(child, axis)
    }

    /// this node's inner extent on the other axis
    ///
    /// in fit(Y) this is the final inner width. in fit(X) this returns the own height limit
    /// when bounded (else unbounded) on round 0 and triggers a relayout round with settled heights
    #[inline(always)]
    pub fn across(&mut self) -> C::Scalar {
        self.cast::<()>().across_inner()
    }

    #[inline(always)]
    pub fn set_extent(&mut self, child: NodeId, extent: C::Scalar) -> C::Scalar {
        self.cast::<()>().set_extent_inner(child, extent)
    }

    #[inline(always)]
    pub fn set_offset(&mut self, child: NodeId, offset: C::Scalar) {
        self.cast::<()>().set_offset_inner(child, offset);
    }

    pub fn request_frame(&mut self) {
        *self.frame_requested = true;
    }

    pub fn context(&self) -> &C {
        self.context
    }

    pub fn context_mut(&mut self) -> &mut C {
        self.context
    }

    pub fn scratch(&self) -> &'a ScratchBuffer {
        &self.bump.storage
    }

    #[inline(always)]
    pub fn set_child_z_index(&mut self, child: NodeId, z_index: i16) {
        self.cast::<()>().set_child_z_index_inner(child, z_index);
    }
}

/// resolves an out of flow node after all flow layout
pub struct PlaceCx<'a, C: Context> {
    kernel: &'a Kernel<C>,
    bump: &'a BumpArena,
    placements: &'a mut [Rect<C::Scalar>],
    z_indices: &'a mut Vec<i16>,
    has_custom_order: &'a mut bool,
    context: &'a mut C,
    frame_requested: &'a mut bool,
    animated: &'a [MotionProps],
    node: NodeId,
    parent: Size<C::Scalar>,
}

impl<C: Context> PlaceCx<'_, C> {
    pub fn node(&self) -> NodeId {
        self.node
    }

    /// the visual parent's size
    pub fn parent(&self) -> Size<C::Scalar> {
        self.parent
    }

    pub fn screen(&self) -> Rect<C::Scalar> {
        self.kernel.screen
    }

    /// lays out this node and returns its current size
    pub fn resolve(&mut self, bounds: Constraints<C::Scalar>) -> Size<C::Scalar> {
        solve_subtree(
            self.kernel,
            self.bump,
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

    pub fn context(&self) -> &C {
        self.context
    }

    pub fn context_mut(&mut self) -> &mut C {
        self.context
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

impl<C: Context> LayoutCx<'_, C> {
    fn fixed_extent_inner(&self, child: NodeId, axis: Axis) -> Option<C::Scalar> {
        let stored = &self.kernel.nodes[child.index()];
        self.size_override(child, axis).or_else(|| {
            let limits = self.kernel.aux[stored.aux.index()?].limits;
            let min = axis.extent(limits.min);
            (min == axis.extent(limits.max)).then_some(min)
        })
    }

    fn across_inner(&mut self) -> C::Scalar {
        if self.axis == Axis::Vertical {
            return self.across;
        }
        let pad = self.padding(self.node).size().height;
        if self.round > 0 {
            return (self.placements[self.node.index()].height - pad).max(C::Scalar::ZERO);
        }
        self.relayout = true;
        let max = self.size_override(self.node, Axis::Vertical).or_else(|| {
            let max = self.limits(self.node).max.height;
            max.is_finite().then_some(max)
        });
        max.map_or(C::Scalar::UNBOUNDED, |height| (height - pad).max(C::Scalar::ZERO))
    }

    #[inline]
    fn set_extent_inner(&mut self, child: NodeId, extent: C::Scalar) -> C::Scalar {
        let clamped = self.constrain(child, self.axis, extent.max(C::Scalar::ZERO));
        let area = &mut self.placements[child.index()];
        match self.axis {
            Axis::Horizontal => {
                area.width = clamped;
                if clamped < self.fits[child.index() - self.root.index()].width {
                    self.squeezed = true;
                }
            }
            Axis::Vertical => area.height = clamped,
        }
        clamped
    }

    #[inline]
    fn set_offset_inner(&mut self, child: NodeId, offset: C::Scalar) {
        let area = &mut self.placements[child.index()];
        match self.axis {
            Axis::Horizontal => area.x = offset.endpoint(self.content_origin.x),
            Axis::Vertical => area.y = offset.endpoint(self.content_origin.y),
        }
    }

    fn set_child_z_index_inner(&mut self, child: NodeId, z_index: i16) {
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
        let root_fit = axis
            .extent(self.fits[0])
            .clamp(axis.extent(bounds.min), axis.extent(bounds.max));
        match axis {
            Axis::Horizontal => {
                self.placements[start].width = root_fit;
                if root_fit < self.fits[0].width {
                    self.squeezed = true;
                }
            }
            Axis::Vertical => self.placements[start].height = root_fit,
        }
        // containers are collected in reverse pre-order, so iterating in reverse visits parents first
        for &index in containers.iter().rev() {
            let index = index as usize;
            let stored = &self.kernel.nodes[index];
            let node = NodeId::new(index);
            let padding = self.padding(node);
            let pad = padding.size();
            let size = self.placements[index].size();
            let inner_w = (size.width - pad.width).max(C::Scalar::ZERO);
            let inner = (axis.extent(size) - axis.extent(pad)).max(C::Scalar::ZERO);
            let kind = &self.kernel.layout_kinds[stored.layout_kind as usize];
            self.node = node;
            self.axis = axis;
            self.across = inner_w;
            self.content_origin = Point::new(padding.left.min(size.width), padding.top.min(size.height));
            self.default_item = kind.default_item;
            (kind.distribute)(self, stored.layout, axis, inner);
        }
    }

    #[inline]
    fn run_fit(&mut self, node: NodeId, axis: Axis, across: C::Scalar) -> C::Scalar {
        let stored = &self.kernel.nodes[node.index()];
        let kind = &self.kernel.layout_kinds[stored.layout_kind as usize];
        self.node = node;
        self.axis = axis;
        self.across = across;
        self.default_item = kind.default_item;
        (kind.fit)(self, stored.layout, axis)
    }

    #[inline]
    fn measure(&mut self, node: NodeId, constraints: Constraints<C::Scalar>) -> Size<C::Scalar> {
        if constraints.min == constraints.max {
            return constraints.min;
        }
        let mut measure = self.kernel.nodes[node.index()].first_measure;
        let mut size = Size::ZERO;
        while let Some(index) = measure.index() {
            let stored = self.kernel.measures[index];
            size = size.max((stored.run)(self.bump, stored.bump_id, self.context, constraints));
            measure = stored.next;
        }
        constraints.constrain(size)
    }

    #[inline]
    fn constrain(&self, node: NodeId, axis: Axis, value: C::Scalar) -> C::Scalar {
        if let Some(fixed) = self.size_override(node, axis) {
            return fixed;
        }
        let Some(index) = self.kernel.nodes[node.index()].aux.index() else {
            return value;
        };
        let limits = self.kernel.aux[index].limits;
        value.clamp(axis.extent(limits.min), axis.extent(limits.max))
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
        self.kernel.nodes[node.index()]
            .aux
            .index()
            .map_or(Sides::all(C::Scalar::ZERO), |index| self.kernel.aux[index].padding)
    }

    #[inline]
    fn limits(&self, node: NodeId) -> Constraints<C::Scalar> {
        self.kernel.nodes[node.index()]
            .aux
            .index()
            .map_or(Constraints::loose(Size::uniform(C::Scalar::UNBOUNDED)), |index| {
                self.kernel.aux[index].limits
            })
    }
}

impl<'a, C: Context, I: 'static> LayoutCx<'a, C, I> {
    #[inline(always)]
    fn as_unit(&self) -> &LayoutCx<'a, C, ()> {
        // safety: repr(C) changes only the item marker and preserves this borrow and lifetime
        unsafe { &*core::ptr::from_ref(self).cast::<LayoutCx<'a, C, ()>>() }
    }

    #[inline(always)]
    fn cast<J>(&mut self) -> &mut LayoutCx<'a, C, J> {
        // safety: repr(C) changes only the item marker and preserves this borrow and lifetime
        unsafe { &mut *core::ptr::from_mut(self).cast::<LayoutCx<'a, C, J>>() }
    }
}
/// resolves layout motion against a subtree's target layout
///
/// - layout first establishes final areas
/// - size animation updates placements and replays layout
/// - position animation applies after layout without replay
pub fn resolve<C: Context>(
    kernel: &mut Kernel<C>,
    bump: &BumpArena,
    context: &mut C,
    root: NodeId,
    bounds: Constraints<C::Scalar>,
    commit: bool,
) -> Size<C::Scalar> {
    // placements start here rather than with each node as building never reads them
    kernel.placements.resize(kernel.nodes.len(), Rect::default());
    let mut size = arrange(kernel, bump, context, root, bounds, &[]);
    if kernel.node_motions.is_empty() {
        return size;
    }
    let start = root.index();
    let end = kernel.nodes[start].subtree_end as usize + 1;
    let nodes = &kernel.nodes[..end];
    // size channels by node index, taken once a motion animates a size
    let mut sizes = None;
    let mut index = start;
    while index < end {
        let stored = &nodes[index];
        if !commit && start != 0 && stored.place.index().is_some() {
            index = stored.subtree_end as usize + 1;
            continue;
        }
        index += 1;
        let Some(record) = stored.aux.index().and_then(|aux| kernel.aux[aux].motion.index()) else {
            continue;
        };
        let NodeMotion {
            node,
            motion: mut config,
        } = kernel.node_motions[record];
        if !commit && !config.properties.intersects(MotionProps::SIZE) {
            continue;
        }
        let id = stored.id;
        if stored.parent == node {
            config.properties = config
                .properties
                .intersection(MotionProps::POSITION | MotionProps::RESIZE);
        }
        let found = kernel.motions.binary_search_by_key(&id, |state| state.id);
        let mut initial = MotionState::new(id, node);
        let state = match found {
            Ok(index) => &mut kernel.motions[index],
            Err(_) => &mut initial,
        };
        let (values, animated) = state.advance(
            kernel.placements[node.index()],
            config,
            kernel.time,
            kernel.resized,
            commit,
        );
        if commit {
            state.node = node;
            state.properties = config.properties;
            state.seen = true;
        }
        let properties = animated.intersection(MotionProps::SIZE);
        if !properties.is_empty() {
            let sizes = sizes.get_or_insert_with(|| {
                let mut sizes = bump.storage.alloc(end);
                sizes.resize(end, MotionProps::NONE);
                sizes
            });
            let area = &mut kernel.placements[node.index()];
            if properties.intersects(MotionProps::WIDTH) {
                area.width = values[2];
            }
            if properties.intersects(MotionProps::HEIGHT) {
                area.height = values[3];
            }
            sizes[node.index()] = properties;
        }
        if let Err(index) = found
            && commit
        {
            kernel.motions.insert(index, initial);
        }
    }
    if let Some(sizes) = &sizes {
        size = arrange(kernel, bump, context, root, bounds, sizes);
    }
    // settled position channels still override reflow from animated sizes
    if commit {
        for state in kernel.motions.iter().filter(|state| state.seen) {
            let area = &mut kernel.placements[state.node.index()];
            if state.properties.intersects(MotionProps::X) {
                area.x = state.animator.values[0];
            }
            if state.properties.intersects(MotionProps::Y) {
                area.y = state.animator.values[1];
            }
        }
    }
    size
}

/// offsets each area by its target
pub fn position<C: Context>(kernel: &mut Kernel<C>) {
    let count = kernel.nodes.len();
    let placements = &mut kernel.placements[..count];
    if kernel.node_motions.is_empty() {
        for index in 1..count {
            let reference = placements[kernel.nodes[index].target.index()];
            let area = &mut placements[index];
            area.x += reference.x;
            area.y += reference.y;
        }
        return;
    }
    for index in 1..count {
        let stored = &kernel.nodes[index];
        let reference = placements[stored.target.index()];
        let area = &mut placements[index];
        area.x += reference.x;
        area.y += reference.y;
        let Some(record) = stored.aux.index().and_then(|aux| kernel.aux[aux].motion.index()) else {
            continue;
        };
        let motion = kernel.node_motions[record].motion;
        // a node that changes reference continues from where it was on screen and its subtree follows
        let id = stored.id;
        let Some(old) = kernel.slots.old(id) else {
            continue;
        };
        // previous nodes belong to another build, so their references are read by value
        let old_reference = kernel.old_nodes[kernel.old_nodes[old].target.index()].id;
        if old_reference == kernel.nodes[stored.target.index()].id {
            continue;
        }
        let Ok(state) = kernel.motions.binary_search_by_key(&id, |state| state.id) else {
            continue;
        };
        kernel.motions[state].flying = true;
        let animator = &mut kernel.motions[state].animator;
        let start = kernel.old_placements[old];
        if motion.properties.intersects(MotionProps::X) && area.x != start.x {
            animator.displace(0, area.x.delta(start.x), kernel.time);
            area.x = start.x;
        }
        if motion.properties.intersects(MotionProps::Y) && area.y != start.y {
            animator.displace(1, area.y.delta(start.y), kernel.time);
            area.y = start.y;
        }
    }
}

pub fn fit<'a, C: Context, L: Layout<C>>(cx: &mut LayoutCx<'a, C>, id: BumpId, axis: Axis) -> C::Scalar {
    let layout = cx.bump.load::<L>(id);
    layout.fit(cx.cast::<L::Item>(), axis)
}

pub fn distribute<'a, C: Context, L: Layout<C>>(cx: &mut LayoutCx<'a, C>, id: BumpId, axis: Axis, extent: C::Scalar) {
    let layout = cx.bump.load::<L>(id);
    layout.distribute(cx.cast::<L::Item>(), axis, extent);
}

pub fn place<C: Context, P: Place<C>>(
    cx: &mut PlaceCx<'_, C>,
    id: BumpId,
    target: Rect<C::Scalar>,
) -> Point<C::Scalar> {
    let bump = cx.bump;
    bump.load::<P>(id).place(cx, target)
}

fn arrange<C: Context>(
    kernel: &mut Kernel<C>,
    bump: &BumpArena,
    context: &mut C,
    node: NodeId,
    bounds: Constraints<C::Scalar>,
    animated: &[MotionProps],
) -> Size<C::Scalar> {
    let mut placements = core::mem::take(&mut kernel.placements);
    let mut z_indices = core::mem::take(&mut kernel.z_indices);
    let mut has_custom_order = kernel.has_custom_order;
    let mut requested = kernel.frame_requested;
    let size = solve_subtree(
        kernel,
        bump,
        &mut placements,
        &mut z_indices,
        &mut has_custom_order,
        context,
        &mut requested,
        animated,
        node,
        bounds,
    );
    if node.index() == 0 && !kernel.places.is_empty() {
        for index in 1..kernel.nodes.len() {
            let stored = &kernel.nodes[index];
            let Some(place) = stored.place.index() else {
                continue;
            };
            let place = kernel.places[place];
            // earlier areas are resolved and relative to their targets
            let mut reference = stored.target;
            let mut origin = Point::ZERO;
            loop {
                let area = placements[reference.index()];
                origin = Point::new(origin.x + area.x, origin.y + area.y);
                let next = kernel.nodes[reference.index()].target;
                if next == reference {
                    break;
                }
                debug_assert!(next.index() < reference.index());
                reference = next;
            }
            let size = placements[stored.target.index()].size();
            let parent = placements[visual_parent(&kernel.aux, stored).index()].size();
            let mut place_cx = PlaceCx {
                kernel,
                bump,
                placements: &mut placements,
                z_indices: &mut z_indices,
                has_custom_order: &mut has_custom_order,
                context,
                frame_requested: &mut requested,
                animated,
                node: NodeId::new(index),
                parent,
            };
            let target = Rect::new(origin.x, origin.y, size.width, size.height);
            let position = (place.run)(&mut place_cx, place.bump_id, target);
            let area = &mut placements[index];
            area.x = position.x - origin.x;
            area.y = position.y - origin.y;
        }
    }
    kernel.placements = placements;
    kernel.z_indices = z_indices;
    kernel.has_custom_order = has_custom_order;
    kernel.frame_requested = requested;
    size
}

#[allow(clippy::too_many_arguments)]
fn solve_subtree<C: Context>(
    kernel: &Kernel<C>,
    bump: &BumpArena,
    placements: &mut [Rect<C::Scalar>],
    z_indices: &mut Vec<i16>,
    has_custom_order: &mut bool,
    context: &mut C,
    frame_requested: &mut bool,
    animated: &[MotionProps],
    root: NodeId,
    mut bounds: Constraints<C::Scalar>,
) -> Size<C::Scalar> {
    let start = root.index();
    let end = kernel.nodes[start].subtree_end as usize + 1;
    let len = end - start;
    let root_scope = kernel.nodes[start].place_scope;

    let mut fits = bump.storage.alloc(len);
    fits.resize(len, Size::ZERO);
    let mut containers = bump.storage.alloc(0);
    let mut cx = LayoutCx {
        kernel,
        bump,
        placements,
        z_indices,
        has_custom_order,
        fits: &mut fits,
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
        item: PhantomData,
    };

    if let Some(index) = kernel.nodes[start].aux.index() {
        let limits = kernel.aux[index].limits;
        bounds = Constraints {
            min: limits.constrain(bounds.min),
            max: limits.constrain(bounds.max),
        };
    }
    if let Some(width) = cx.size_override(root, Axis::Horizontal) {
        bounds.min.width = width;
        bounds.max.width = width;
    }
    if let Some(height) = cx.size_override(root, Axis::Vertical) {
        bounds.min.height = height;
        bounds.max.height = height;
    }

    loop {
        cx.squeezed = false;
        // 1. fit x (reverse)
        for index in (start..end).rev() {
            let stored = &kernel.nodes[index];
            if stored.place_scope != root_scope {
                continue;
            }
            let node = NodeId::new(index);
            let local = index - start;
            let has_layout = stored.layout.offset().is_some();
            if has_layout && cx.round == 0 {
                containers.push(index as u32);
            }
            let aux = stored.aux.index().map(|index| &kernel.aux[index]);
            let mut fit_x = C::Scalar::ZERO;
            let mut leaf_h = C::Scalar::ZERO;
            if stored.first_measure.index().is_some() {
                let mut limits = aux.map_or(Constraints::loose(Size::uniform(C::Scalar::UNBOUNDED)), |aux| {
                    aux.limits
                });
                if let Some(width) = cx.size_override(node, Axis::Horizontal) {
                    limits.min.width = width;
                    limits.max.width = width;
                }
                if let Some(height) = cx.size_override(node, Axis::Vertical) {
                    limits.min.height = height;
                    limits.max.height = height;
                }
                let measured = cx.measure(node, limits);
                fit_x = measured.width;
                leaf_h = measured.height;
            }
            if has_layout {
                let fixed = cx.size_override(node, Axis::Horizontal).or_else(|| {
                    let limits = aux?.limits;
                    (limits.min.width == limits.max.width).then_some(limits.min.width)
                });
                if let Some(fixed) = fixed {
                    cx.fits[local].width = fixed;
                } else {
                    let content_x = cx.run_fit(node, Axis::Horizontal, C::Scalar::ZERO);
                    let pad_w = aux.map_or(C::Scalar::ZERO, |aux| aux.padding.size().width);
                    fit_x = fit_x.max(content_x.endpoint(pad_w));
                    cx.fits[local].width =
                        aux.map_or(fit_x, |aux| fit_x.clamp(aux.limits.min.width, aux.limits.max.width));
                }
                if cx.round == 0 {
                    cx.fits[local].height = leaf_h;
                }
            } else {
                cx.fits[local].width = cx.size_override(node, Axis::Horizontal).unwrap_or_else(|| {
                    aux.map_or(fit_x, |aux| fit_x.clamp(aux.limits.min.width, aux.limits.max.width))
                });
                cx.fits[local].height = cx.size_override(node, Axis::Vertical).unwrap_or_else(|| {
                    aux.map_or(leaf_h, |aux| leaf_h.clamp(aux.limits.min.height, aux.limits.max.height))
                });
            }
        }

        // 2. distribute x (forward)
        cx.distribute_axis(Axis::Horizontal, &containers, start, bounds);

        // 3. fit y (reverse)
        if cx.squeezed {
            for index in (start..end).rev() {
                let stored = &kernel.nodes[index];
                if stored.place_scope != root_scope {
                    continue;
                }
                let node = NodeId::new(index);
                let local = index - start;
                let aux = stored.aux.index().map(|index| &kernel.aux[index]);
                let assigned_w = cx.placements[index].width;
                let mut fit_y = C::Scalar::ZERO;
                if stored.first_measure.index().is_some() {
                    fit_y = if assigned_w < cx.fits[local].width || (cx.round > 0 && stored.layout.offset().is_some()) {
                        let mut limits = aux.map_or(Constraints::loose(Size::uniform(C::Scalar::UNBOUNDED)), |aux| {
                            aux.limits
                        });
                        limits.min.width = assigned_w;
                        limits.max.width = assigned_w;
                        if let Some(height) = cx.size_override(node, Axis::Vertical) {
                            limits.min.height = height;
                            limits.max.height = height;
                        }
                        cx.measure(node, limits).height
                    } else {
                        cx.fits[local].height
                    };
                }
                if stored.layout.offset().is_some() {
                    let fixed = cx.size_override(node, Axis::Vertical).or_else(|| {
                        let limits = aux?.limits;
                        (limits.min.height == limits.max.height).then_some(limits.min.height)
                    });
                    if let Some(fixed) = fixed {
                        cx.fits[local].height = fixed;
                        continue;
                    }
                    let pad = aux.map_or(Size::ZERO, |aux| aux.padding.size());
                    let inner_w = (assigned_w - pad.width).max(C::Scalar::ZERO);
                    let content_y = cx.run_fit(node, Axis::Vertical, inner_w);
                    fit_y = fit_y.max(content_y.endpoint(pad.height));
                }
                cx.fits[local].height = cx.size_override(node, Axis::Vertical).unwrap_or_else(|| {
                    aux.map_or(fit_y, |aux| fit_y.clamp(aux.limits.min.height, aux.limits.max.height))
                });
            }
        } else {
            for &index in containers.iter() {
                let index = index as usize;
                let stored = &kernel.nodes[index];
                let node = NodeId::new(index);
                let local = index - start;
                let aux = stored.aux.index().map(|index| &kernel.aux[index]);
                let fixed = cx.size_override(node, Axis::Vertical).or_else(|| {
                    let limits = aux?.limits;
                    (limits.min.height == limits.max.height).then_some(limits.min.height)
                });
                if let Some(fixed) = fixed {
                    cx.fits[local].height = fixed;
                    continue;
                }
                let pad = aux.map_or(Size::ZERO, |aux| aux.padding.size());
                let inner_w = (cx.placements[index].width - pad.width).max(C::Scalar::ZERO);
                let content_y = cx.run_fit(node, Axis::Vertical, inner_w);
                let mut fit_y = content_y.endpoint(pad.height);
                if stored.first_measure.index().is_some() {
                    let leaf_h = if cx.round > 0 {
                        let mut limits = aux.map_or(Constraints::loose(Size::uniform(C::Scalar::UNBOUNDED)), |aux| {
                            aux.limits
                        });
                        if let Some(width) = cx.size_override(node, Axis::Horizontal) {
                            limits.min.width = width;
                            limits.max.width = width;
                        }
                        if let Some(height) = cx.size_override(node, Axis::Vertical) {
                            limits.min.height = height;
                            limits.max.height = height;
                        }
                        cx.measure(node, limits).height
                    } else {
                        cx.fits[local].height
                    };
                    fit_y = fit_y.max(leaf_h);
                }
                cx.fits[local].height =
                    aux.map_or(fit_y, |aux| fit_y.clamp(aux.limits.min.height, aux.limits.max.height));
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
