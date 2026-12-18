//! generational arena
//!
//! removed slots are reused, and stale indices from earlier generations miss

use alloc::vec::Vec;
use core::{fmt, marker::PhantomData, mem::ManuallyDrop, num::NonZeroU64};

pub struct Arena<T> {
    slots: Vec<Slot<T>>,
    free_head: u32,
    len: usize,
}

impl<T> Arena<T> {
    pub const fn new() -> Self {
        Self {
            slots: Vec::new(),
            free_head: 0,
            len: 0,
        }
    }

    pub fn insert(&mut self, value: T) -> Index<T> {
        self.insert_with(|_| value)
    }

    pub fn insert_with(&mut self, create: impl FnOnce(Index<T>) -> T) -> Index<T> {
        if let Some(slot) = self.slots.get_mut(self.free_head as usize) {
            let generation = slot.generation | 1;
            let id = Index::from(
                NonZeroU64::new((u64::from(generation) << 32) | u64::from(self.free_head)).unwrap(),
            );
            let value = create(id);
            // the free list contains only vacant slots
            self.free_head = unsafe { slot.data.next_free };
            slot.data.value = ManuallyDrop::new(value);
            slot.generation = generation;
            self.len += 1;
            return id;
        }

        assert!(self.slots.len() < u32::MAX as usize, "too many arena values");
        let id = Index::from(NonZeroU64::new((1_u64 << 32) | self.slots.len() as u64).unwrap());
        self.slots.push(Slot {
            generation: 1,
            data: SlotData {
                value: ManuallyDrop::new(create(id)),
            },
        });
        self.free_head = self.slots.len() as u32;
        self.len += 1;
        id
    }

    pub fn get(&self, id: Index<T>) -> Option<&T> {
        let bits = id.0.get();
        let slot = self.slots.get(bits as u32 as usize)?;
        if slot.generation & 1 == 0 || slot.generation != (bits >> 32) as u32 {
            return None;
        }
        // odd generations contain an initialized value
        Some(unsafe { &slot.data.value })
    }

    pub fn get_mut(&mut self, id: Index<T>) -> Option<&mut T> {
        let bits = id.0.get();
        let slot = self.slots.get_mut(bits as u32 as usize)?;
        if slot.generation & 1 == 0 || slot.generation != (bits >> 32) as u32 {
            return None;
        }
        // odd generations contain an initialized value
        Some(unsafe { &mut slot.data.value })
    }

    pub fn remove(&mut self, id: Index<T>) -> Option<T> {
        let bits = id.0.get();
        let index = bits as u32;
        let slot = self.slots.get_mut(index as usize)?;
        if slot.generation & 1 == 0 || slot.generation != (bits >> 32) as u32 {
            return None;
        }
        // move the occupied value out before linking the vacant slot
        let value = unsafe { ManuallyDrop::take(&mut slot.data.value) };
        self.len -= 1;
        slot.generation = slot.generation.wrapping_add(1);
        slot.data.next_free = self.free_head;
        self.free_head = index;
        Some(value)
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&mut T) -> bool) {
        for index in 0..self.slots.len() {
            let slot = &mut self.slots[index];
            if slot.generation & 1 != 0
                // odd generations contain an initialized value
                && !keep(unsafe { &mut slot.data.value })
            {
                let id = NonZeroU64::new((u64::from(slot.generation) << 32) | index as u64).unwrap();
                self.remove(id.into());
            }
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl<T> Default for Arena<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[repr(transparent)]
pub struct Index<T>(NonZeroU64, PhantomData<fn() -> T>);

impl<T> From<NonZeroU64> for Index<T> {
    fn from(value: NonZeroU64) -> Self {
        Self(value, PhantomData)
    }
}

impl<T> TryFrom<u64> for Index<T> {
    type Error = ();

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        NonZeroU64::new(value).map(Self::from).ok_or(())
    }
}

impl<T> From<Index<T>> for u64 {
    fn from(index: Index<T>) -> Self {
        index.0.get()
    }
}

impl<T> Copy for Index<T> {}

impl<T> Clone for Index<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> PartialEq for Index<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<T> Eq for Index<T> {}

impl<T> fmt::Debug for Index<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_tuple("Index").field(&self.0).finish()
    }
}

struct Slot<T> {
    generation: u32,
    data: SlotData<T>,
}

union SlotData<T> {
    value: ManuallyDrop<T>,
    next_free: u32,
}

impl<T> Drop for Slot<T> {
    fn drop(&mut self) {
        if self.generation & 1 != 0 {
            // vacant slots have already had their value removed
            unsafe { ManuallyDrop::drop(&mut self.data.value) };
        }
    }
}
