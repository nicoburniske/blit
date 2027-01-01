//! stored nodes of the tree and the side tables they index

use crate::*;

/// identifies a node only during the current render
///
/// do not store this across renders
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId(u32);

impl NodeId {
    #[inline]
    pub(crate) fn new(index: usize) -> Self {
        assert!(index < Slots::KEPT as usize, "too many frame nodes");
        Self(index as u32)
    }

    #[inline]
    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Clone, Copy)]
pub enum FocusRequest {
    Keep,
    Clear,
    Focus(Id),
}

// keep this under 64 bytes to fit in a cache line
pub struct StoredNode {
    pub id: Id,
    pub parent: NodeId,
    pub subtree_end: u32,
    pub first_measure: StoredMeasureId,
    pub last_paint: StoredPaintId,
    pub layout: BumpId,
    pub layout_kind: u16,
    pub aux: AuxId,
    pub place: PlaceId,
    pub place_scope: NodeId,
    pub item: BumpId,
    pub target: NodeId,
    pub interactive: bool,
    // set by Ui::parent, input inside does not bubble past this node
    pub moved: bool,
}

// settings most nodes leave unset, kept apart so nodes stay small
#[derive(Clone, Copy)]
pub struct Aux<T> {
    pub visual_parent: NodeId,
    pub clip: Option<Corners<T>>,
    pub constraints: Constraints<T>,
    pub padding: Sides<T>,
    pub hit: Sides<T>,
    pub motion: NodeMotionId,
}

// the parent a node stacks, clips and contains its size within
pub fn visual_parent<T>(aux: &[Aux<T>], stored: &StoredNode) -> NodeId {
    stored
        .aux
        .index()
        .map_or(stored.parent, |index| aux[index].visual_parent)
}

#[derive(Clone, Copy)]
pub struct NodeMotion {
    pub node: NodeId,
    pub motion: Motion,
}

#[derive(Clone, Copy)]
pub struct ResolvedClip<T> {
    pub parent: ResolvedClipId,
    pub depth: u32,
    pub area: Rect<T>,
    pub radius: Corners<T>,
    pub bounds: Rect<T>,
}

pub enum StoredMeasure<C: Context> {
    Static {
        intrinsic: Intrinsic<Size<C::Scalar>>,
        next: StoredMeasureId,
    },
    Dynamic {
        run: fn(&BumpArena, BumpId, &mut C, Size<Option<C::Scalar>>) -> Intrinsic<Size<C::Scalar>>,
        bump_id: BumpId,
        next: StoredMeasureId,
    },
}

impl<C: Context> Clone for StoredMeasure<C> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<C: Context> Copy for StoredMeasure<C> {}

pub struct StoredPaint<C: Context> {
    pub run: fn(&BumpArena, &ScratchBuffer, BumpId, &mut C, Rect<C::Scalar>),
    pub bump_id: BumpId,
    pub next: StoredPaintId,
}

impl<C: Context> Clone for StoredPaint<C> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<C: Context> Copy for StoredPaint<C> {}

pub struct StoredPlace<C: Context> {
    pub bump_id: BumpId,
    pub run: for<'a> fn(&mut PlaceCx<'a, C>, BumpId, Rect<C::Scalar>) -> Point<C::Scalar>,
}

impl<C: Context> Clone for StoredPlace<C> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<C: Context> Copy for StoredPlace<C> {}

#[derive(Clone, Copy)]
pub struct Index<T>(pub u32, PhantomData<fn() -> T>);

impl<T> Index<T> {
    pub const NONE: Self = Self(u32::MAX, PhantomData);

    pub fn new(index: usize) -> Self {
        Self(u32::try_from(index).expect("too many frame values"), PhantomData)
    }

    pub fn index(&self) -> Option<usize> {
        (self.0 != u32::MAX).then_some(self.0 as usize)
    }
}

// head of a node's prepended measure list with the top bit set if any entry is Dynamic
#[derive(Clone, Copy)]
pub struct StoredMeasureId(u32);

impl StoredMeasureId {
    pub const NONE: Self = Self(u32::MAX);
    const DYNAMIC: u32 = 1 << 31;

    pub fn new(index: usize, dynamic: bool) -> Self {
        assert!(index < (Self::DYNAMIC - 1) as usize, "too many frame values");
        Self(index as u32 | if dynamic { Self::DYNAMIC } else { 0 })
    }

    #[inline]
    pub fn index(self) -> Option<usize> {
        (self.0 != u32::MAX).then_some((self.0 & !Self::DYNAMIC) as usize)
    }

    #[inline]
    pub fn is_dynamic(self) -> bool {
        self.0 != u32::MAX && (self.0 & Self::DYNAMIC) != 0
    }
}

pub type StoredPaintId = Index<StoredPaint<()>>;
pub type AuxId = Index<Aux<()>>;
pub type PlaceId = Index<StoredPlace<()>>;
pub type NodeMotionId = Index<NodeMotion>;
pub type ResolvedClipId = Index<ResolvedClip<()>>;

pub struct LayoutKind<C: Context> {
    pub type_id: TypeId,
    pub measure: for<'a> fn(&mut LayoutCx<'a, C>, BumpId, Axis) -> Intrinsic<C::Scalar>,
    pub distribute: for<'a> fn(&mut LayoutCx<'a, C>, BumpId, Axis, C::Scalar),
    pub default_item: BumpId,
}

/// ids of the nodes in the current and previous build
///
/// a node inherits the id of the node it matches in the previous build, or takes a dead slot.
/// a slot lives while the current or previous build used it, by building its node or by naming
/// it before or without building it. once a whole build leaves it unused it is dead, and taking
/// it again moves its generation on so ids kept elsewhere stop resolving.
///
/// slots remember the build that last used them, so a build clears and sweeps nothing
#[derive(Default)]
pub struct Slots {
    slots: Vec<Slot>,
    names: Names,
    build: u32,
    // where the search for a dead slot resumes in this build
    sweep: u32,
}

#[derive(Clone, Copy)]
struct Slot {
    generation: NonZeroU32,
    // the last build that used it
    build: u32,
    // its node in that build or KEPT
    node: u32,
    // its node in the build before or KEPT / NONE
    old: u32,
}

impl Slots {
    /// no node, as for a slot without one or a node new to this build
    pub const NONE: u32 = u32::MAX;
    // slot kept through the build without a node
    const KEPT: u32 = u32::MAX - 1;

    /// starts a build, so the current nodes become the previous build's
    pub fn begin(&mut self) {
        self.build = self.build.wrapping_add(1);
        self.sweep = 0;
        if self.slots.is_empty() {
            self.alloc();
        }
    }

    /// whether another node of this build already holds `id`
    #[inline]
    pub fn claimed(&self, id: Id) -> bool {
        let slot = &self.slots[id.slot as usize];
        slot.build == self.build && slot.node < Self::KEPT
    }

    /// assigns `id` to `node`
    #[inline]
    pub fn set(&mut self, id: Id, node: NodeId) {
        self.touch(id.slot as usize).node = node.0;
    }

    /// keeps `id` through this build without a node
    #[inline]
    pub fn keep(&mut self, id: Id) {
        if self.live(id) {
            self.touch(id.slot as usize);
        }
    }

    /// whether `id` is live and already used in this build
    #[inline]
    pub fn is_kept(&self, id: Id) -> bool {
        self.live(id) && self.slots[id.slot as usize].build == self.build
    }

    pub fn alloc(&mut self) -> Id {
        let build = self.build;
        // slots before the sweep stay live through this build, as only a new build kills them
        let mut index = self.sweep as usize;
        while self
            .slots
            .get(index)
            .is_some_and(|slot| build.wrapping_sub(slot.build) <= 1)
        {
            index += 1;
        }
        self.sweep = u32::try_from(index + 1).expect("too many ids");
        let generation = self.slots.get(index).map_or(NonZeroU32::MIN, |slot| {
            slot.generation.checked_add(1).unwrap_or(NonZeroU32::MIN)
        });
        let slot = Slot {
            generation,
            build,
            node: Self::KEPT,
            old: Self::NONE,
        };
        if index == self.slots.len() {
            self.slots.push(slot);
        } else {
            self.slots[index] = slot;
        }
        Id {
            slot: index as u32,
            generation,
        }
    }

    /// the node holding `id` in the current build
    #[inline]
    pub fn node(&self, id: Id) -> Option<NodeId> {
        let slot = self.slots.get(id.slot as usize)?;
        (slot.generation == id.generation && slot.build == self.build && slot.node < Self::KEPT)
            .then_some(NodeId(slot.node))
    }

    /// the node holding `id` in the previous build
    #[inline]
    pub fn old(&self, id: Id) -> Option<usize> {
        let slot = self.slots.get(id.slot as usize).filter(|_| self.live(id))?;
        // a slot this build has not used yet still holds its node from the previous one
        let old = if slot.build == self.build { slot.old } else { slot.node };
        (old < Self::KEPT).then_some(old as usize)
    }

    /// the id keyed `key` in `scope`, taking a slot when nothing holds the name yet
    pub fn name(&mut self, scope: Id, key: u64) -> Id {
        let mut bucket = 0;
        if !self.names.table.is_empty() {
            bucket = self.names.probe(scope, key);
            let index = self.names.table[bucket];
            if index != Names::EMPTY {
                let id = self.names.entries[index as usize].id;
                if self.live(id) {
                    return id;
                }
                // a dead entry for the name takes the new id
                let id = self.alloc();
                self.names.entries[index as usize].id = id;
                return id;
            }
        }
        let id = self.alloc();
        if self.names.entries.len() + 1 > self.names.table.len() / 2 {
            // dead names go once the table fills, so it grows only for live ones
            let mut entries = core::mem::take(&mut self.names.entries);
            entries.retain(|name| self.live(name.id));
            entries.push(Name { scope, key, id });
            self.names.entries = entries;
            self.names.rebuild();
        } else {
            let index = u32::try_from(self.names.entries.len()).expect("too many names");
            self.names.entries.push(Name { scope, key, id });
            self.names.table[bucket] = index;
        }
        id
    }

    /// the id keyed `key` in `scope`, if anything holds the name
    pub fn find(&self, scope: Id, key: u64) -> Option<Id> {
        // entries of dead slots stay until the table fills
        let index = (!self.names.table.is_empty()).then(|| self.names.table[self.names.probe(scope, key)])?;
        let id = self.names.entries.get(index as usize)?.id;
        self.live(id).then_some(id)
    }

    #[inline]
    fn live(&self, id: Id) -> bool {
        self.slots
            .get(id.slot as usize)
            .is_some_and(|slot| slot.generation == id.generation && self.build.wrapping_sub(slot.build) <= 1)
    }

    // marks a live slot used in this build, so its node so far is the previous build's
    #[inline]
    fn touch(&mut self, index: usize) -> &mut Slot {
        let build = self.build;
        let slot = &mut self.slots[index];
        if slot.build != build {
            slot.old = slot.node;
            slot.node = Self::KEPT;
            slot.build = build;
        }
        slot
    }
}

/// a node's place in the previous build and its child there to try first
#[derive(Clone, Copy)]
pub struct Cursor {
    pub old: u32,
    pub next: u32,
}

/// entry on the open node site stack
#[derive(Clone, Copy)]
pub struct Site {
    /// is `None` for a parent taken over by `Container::into_child`, with its node index in `ordinal`
    pub location: Option<&'static Location<'static>>,
    /// the ordinal of its latest child
    pub ordinal: u32,
    /// whether its next child may still be among the previous children
    ///
    /// a site numbers its children from zero without gaps in every build, so once one of them
    /// matches nothing the later ones cannot match either, and skipping their search keeps a
    /// site that replaces another linear
    pub scan: bool,
}

/// how a node is told apart from its siblings
#[derive(Clone, Copy)]
pub enum Mark {
    /// built from a call site, repeats told apart by their order
    Site(&'static Location<'static>, u32),
    /// keyed in a scope already used in this build
    Key(u32, u64),
    /// repeating a key or keyed in an unused scope, found by name alone
    Named,
}

impl Mark {
    #[inline]
    pub fn is_site(self, location: &Location<'_>, ordinal: u32) -> bool {
        matches!(self, Self::Site(other, other_ordinal) if other_ordinal == ordinal && same_place(other, location))
    }
}

/// whether two locations are one call site, as copies of one may not share an address
#[inline]
pub fn same_place(site: &Location<'_>, other: &Location<'_>) -> bool {
    // out of line so other sites are told apart by line and column without a call
    #[cold]
    fn same_file(site: &Location<'_>, other: &Location<'_>) -> bool {
        site.file() == other.file()
    }
    core::ptr::eq(site, other)
        || (site.line() == other.line() && site.column() == other.column() && same_file(site, other))
}

/// ids of keyed nodes by scope and key, open addressed
///
/// buckets come from mixing the scope and key, entries compare exactly
#[derive(Default)]
struct Names {
    entries: Vec<Name>,
    // entry indices, at most half full
    table: Vec<u32>,
}

// a key in a scope and the id it names
#[derive(Clone, Copy)]
struct Name {
    scope: Id,
    key: u64,
    id: Id,
}

impl Names {
    const EMPTY: u32 = u32::MAX;

    fn rebuild(&mut self) {
        self.table.clear();
        if self.entries.is_empty() {
            return;
        }
        self.table
            // a quarter full so as many names again fit before the next compaction
            .resize((self.entries.len() * 4).next_power_of_two(), Self::EMPTY);
        for index in 0..self.entries.len() {
            let Name { scope, key, .. } = self.entries[index];
            let bucket = self.probe(scope, key);
            self.table[bucket] = index as u32;
        }
    }

    // the bucket holding the name, or the empty one where it would go
    fn probe(&self, scope: Id, key: u64) -> usize {
        let mask = self.table.len() - 1;
        let mixed = (key ^ u64::from(scope.slot).rotate_left(32)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut bucket = (mixed >> (64 - self.table.len().trailing_zeros())) as usize;
        loop {
            let index = self.table[bucket];
            if index == Self::EMPTY {
                return bucket;
            }
            let name = self.entries[index as usize];
            if name.scope == scope && name.key == key {
                return bucket;
            }
            bucket = (bucket + 1) & mask;
        }
    }
}

/// a scope made at a call site on a node
#[derive(Clone, Copy)]
pub struct CallScope {
    pub call: Call,
    pub id: Id,
}

/// call keyed retained entries with stable indices during a build
pub struct CallTable<T> {
    entries: UnsafeCell<Vec<CallEntry<T>>>,
    sorted: usize,
}

struct CallEntry<T> {
    call: Call,
    seen: bool,
    value: T,
}

impl<T> Default for CallTable<T> {
    fn default() -> Self {
        Self {
            entries: UnsafeCell::new(Vec::new()),
            sorted: 0,
        }
    }
}

impl<T> CallTable<T> {
    /// takes existing entries for a build, marking them unseen and locking their sorted prefix
    pub fn begin(&mut self) -> Self {
        let mut entries = core::mem::take(self.entries.get_mut());
        for entry in &mut entries {
            entry.seen = false;
        }
        let sorted = entries.len();
        self.sorted = 0;
        Self {
            entries: UnsafeCell::new(entries),
            sorted,
        }
    }

    /// sorts any newly appended entries into place after a build
    pub fn finish(self) -> Self {
        let mut entries = self.entries.into_inner();
        if entries.len() > self.sorted {
            entries.sort_unstable_by_key(|entry| entry.call);
        }
        let sorted = entries.len();
        Self {
            entries: UnsafeCell::new(entries),
            sorted,
        }
    }

    /// drops entries not seen during the last build
    pub fn retain_seen(&mut self) {
        let entries = self.entries.get_mut();
        entries.retain(|entry| entry.seen);
        self.sorted = entries.len();
    }

    /// iterates values outside of a build
    pub fn values(&self) -> impl Iterator<Item = &T> {
        // safety: only called outside Tree::build when no mutable borrow is live
        let entries = unsafe { &*self.entries.get() };
        entries.iter().map(|entry| &entry.value)
    }

    /// resolves or appends an entry for `call` without shifting existing indices
    pub fn resolve(&self, mut call: Call, make: impl FnOnce() -> T) -> usize {
        // safety: no other reference to entries is live during this borrow
        let entries = unsafe { &mut *self.entries.get() };
        let index = loop {
            match entries[..self.sorted].binary_search_by_key(&call, |entry| entry.call) {
                Ok(index) if entries[index].seen => call.repeat += 1,
                Ok(index) => break index,
                Err(_) => {
                    for existing in &entries[self.sorted..] {
                        if existing.call.owner == call.owner
                            && same_place(existing.call.location, call.location)
                            && existing.call.repeat >= call.repeat
                        {
                            call.repeat = existing.call.repeat + 1;
                        }
                    }
                    let index = entries.len();
                    entries.push(CallEntry {
                        call,
                        seen: false,
                        value: make(),
                    });
                    break index;
                }
            }
        };
        entries[index].seen = true;
        index
    }

    #[inline]
    pub fn with<R>(&self, index: usize, f: impl FnOnce(&T) -> R) -> R {
        // safety: indices never shift during build and f does not reenter this table
        let entries = unsafe { &*self.entries.get() };
        f(&entries[index].value)
    }

    #[inline]
    pub fn with_mut<R>(&self, index: usize, f: impl FnOnce(&mut T) -> R) -> R {
        // safety: indices never shift during build and f does not reenter this table
        let entries = unsafe { &mut *self.entries.get() };
        f(&mut entries[index].value)
    }
}

/// a call site on a node, the key of its animations and timers
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Call {
    pub owner: Id,
    // compared by content as copies of one call site may not share an address
    pub location: &'static Location<'static>,
    // calls from one site repeat within a frame, so their order tells them apart
    pub repeat: u32,
}

impl Call {
    pub fn new(owner: Id, location: &'static Location<'static>) -> Self {
        Self {
            owner,
            location,
            repeat: 0,
        }
    }
}

impl Ord for Call {
    #[inline]
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        let (location, other_location) = (self.location, other.location);
        // the file last and only between copies of a call site, as it compares as a string
        self.owner
            .cmp(&other.owner)
            .then_with(|| location.line().cmp(&other_location.line()))
            .then_with(|| location.column().cmp(&other_location.column()))
            .then_with(|| self.repeat.cmp(&other.repeat))
            .then_with(|| match core::ptr::eq(location, other_location) {
                true => core::cmp::Ordering::Equal,
                false => location.file().cmp(other_location.file()),
            })
    }
}

impl PartialOrd for Call {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
