use std::rc::Rc;

use blit::internal::bump::{Bump, Offset, Slice};

#[test]
fn scratch_preserves_live_buffers_and_reuses_storage() {
    let mut buffer = blit::ScratchBuffer::default();
    for i in 0..2 {
        let mut first = buffer.alloc::<u64>(4);
        first.extend((0..8).filter(|index| index % 2 == 0).map(|_| 17));
        let mut second = buffer.alloc::<u128>(2);
        second.resize(2, 31);
        assert_eq!(second.as_ptr().addr() % align_of::<u128>(), 0);
        assert_eq!(&*first, &[17; 4]);
        drop(first);
        let mut third = buffer.alloc::<u8>(8);
        third.resize(8, 47);
        let text = buffer.fmt(format_args!("frame {i}"));
        assert_eq!(&*text, format!("frame {i}"));
        assert_eq!(&*second, &[31, 31]);
        drop(text);
        drop(second);
        drop(third);
        buffer.prepare();
    }
}

#[test]
fn scratch_grows_in_place_or_spills_without_clobbering() {
    let mut buffer = blit::ScratchBuffer::default();
    for frame in 0..2 {
        let mut first = buffer.alloc::<u32>(0);
        first.extend(0..64);
        let mut second = buffer.alloc::<u32>(1);
        second.push(7);
        // after prepare reserves the peak both guards fit in place back to back
        if frame == 1 {
            assert_eq!(second.as_ptr().addr(), first.as_ptr().addr() + 64 * size_of::<u32>());
        }
        // first is no longer the newest so growing must spill rather than overwrite second
        first.extend(64..128);
        assert!(first.iter().copied().eq(0..128));
        assert_eq!(&*second, &[7]);
        drop(second);
        drop(first);
        buffer.prepare();
    }
}

#[test]
fn preserves_alignment_and_values_across_growth() {
    #[repr(C, align(64))]
    struct Aligned([u64; 8]);

    let mut bump = Bump::default();
    let first = bump.push(17_u8);
    let second = bump.push(23_u8);
    let numbers = bump.extend([31_u64, 47].into_iter());
    let aligned = bump.push(Aligned([59; 8]));
    assert_eq!(second.byte(), 1);
    assert_eq!(numbers.offset.byte(), 8);
    assert_eq!(aligned.byte(), 64);
    assert_eq!(size_of::<Offset<Aligned>>(), 4);
    assert_eq!(size_of::<Slice<Aligned>>(), 8);
    bump.reserve(4096);
    assert_eq!(bump.as_ptr().addr() % 64, 0);
    // safety: the offsets identify initialized values after growth
    unsafe {
        assert_eq!(*bump.get(first), 17);
        assert_eq!(*bump.get(second), 23);
        assert_eq!(bump.slice(numbers), &[31, 47]);
        assert_eq!(bump.get(aligned).0, [59; 8]);
        *bump.get_mut(first) = 19;
        bump.get_mut(aligned).0[0] = 61;
        assert_eq!(*bump.get(first), 19);
        assert_eq!(bump.get(aligned).0[0], 61);
    }
    let capacity = bump.capacity();
    bump.clear();
    assert_eq!(bump.push(61_u64).byte(), 0);
    assert_eq!(bump.capacity(), capacity);
    // safety: an empty slice does not access storage
    assert!(unsafe { bump.slice(Slice::<u64>::EMPTY) }.is_empty());
}

#[test]
fn drops_owned_values_on_clear_and_drop() {
    let resource = Rc::new(());
    {
        let mut bump = Bump::default();
        bump.push(resource.clone());
        bump.reserve(4096);
        assert_eq!(Rc::strong_count(&resource), 2);
        bump.clear();
        assert_eq!(Rc::strong_count(&resource), 1);
        bump.push(resource.clone());
    }
    assert_eq!(Rc::strong_count(&resource), 1);
}
