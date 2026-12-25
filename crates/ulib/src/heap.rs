use core::ptr::{NonNull, null_mut};

pub const ALIGNMENT: usize = 16;
const HEADER: usize = size_of::<Block>();
const LARGEST_SMALL: usize = 1024;
const SMALL_SIZES: usize = LARGEST_SMALL / ALIGNMENT + 1;
const SLAB: usize = 64 * 1024;
const PAGE: usize = 4096;

/// `bytes` counts this header. `next` only means something while the block is free.
#[repr(C, align(16))]
struct Block {
    bytes: usize,
    next: *mut Block,
}

/// # Safety
/// `more` returns memory of that size that nothing else uses, aligned to 16 bytes, or `None`.
pub unsafe trait Source {
    fn more(&mut self, bytes: usize) -> Option<NonNull<u8>>;
}

/// Small blocks go back to a list of their own size. Large ones are kept in the order of their addresses, so that
/// neighbours join when they are freed.
pub struct Heap<S> {
    source: S,
    small: [*mut Block; SMALL_SIZES],
    large: *mut Block,
    slab: *mut Block,
}

// SAFETY: the heap owns the blocks that its pointers lead to.
unsafe impl<S: Send> Send for Heap<S> {}

impl<S: Source> Heap<S> {
    pub const fn new(source: S) -> Self {
        Self { source, small: [null_mut(); SMALL_SIZES], large: null_mut(), slab: null_mut() }
    }

    pub fn allocate(&mut self, bytes: usize) -> *mut u8 {
        let Some(bytes) = bytes.max(1).checked_next_multiple_of(ALIGNMENT).and_then(|bytes| bytes.checked_add(HEADER))
        else {
            return null_mut();
        };
        let block = if bytes <= LARGEST_SMALL { self.take_small(bytes) } else { self.take_large(bytes) };
        if block.is_null() { null_mut() } else { block.wrapping_add(1).cast() }
    }

    fn take_small(&mut self, bytes: usize) -> *mut Block {
        let list = &mut self.small[bytes / ALIGNMENT];
        if !list.is_null() {
            let block = *list;
            // SAFETY: the blocks in the list are free, and so belong to the heap.
            *list = unsafe { (*block).next };
            return block;
        }
        // SAFETY: the slab is free and belongs to the heap.
        if self.slab.is_null() || unsafe { (*self.slab).bytes } < bytes + HEADER {
            let slab = self.take_large(SLAB);
            if slab.is_null() {
                return null_mut();
            }
            self.keep_rest_of_slab();
            self.slab = slab;
        }
        let block = self.slab;
        // SAFETY: the slab is larger than `bytes` and has room for another header after that.
        unsafe { self.slab = split(block, bytes) };
        block
    }

    fn keep_rest_of_slab(&mut self) {
        let rest = self.slab;
        // SAFETY: the rest of a slab is free and belongs to the heap.
        if let Some(rest) = unsafe { rest.as_mut() } {
            let list = &mut self.small[rest.bytes.min(LARGEST_SMALL) / ALIGNMENT];
            rest.next = *list;
            *list = rest;
        }
    }

    fn take_large(&mut self, bytes: usize) -> *mut Block {
        loop {
            let mut link = &raw mut self.large;
            // SAFETY: `link` is the head of the list or the `next` of a free block, and the heap owns all of them.
            unsafe {
                while let Some(block) = (*link).as_mut() {
                    if block.bytes >= bytes {
                        if block.bytes - bytes > LARGEST_SMALL {
                            let rest = split(block, bytes);
                            (*rest).next = block.next;
                            *link = rest;
                        } else {
                            *link = block.next;
                        }
                        return block;
                    }
                    link = &raw mut block.next;
                }
            }
            let Some(wanted) = bytes.max(SLAB).checked_next_multiple_of(PAGE) else { return null_mut() };
            let Some(start) = self.source.more(wanted) else { return null_mut() };
            let block = start.as_ptr().cast::<Block>();
            // SAFETY: the memory is new, aligned and large enough for the header.
            unsafe { block.write(Block { bytes: wanted, next: null_mut() }) };
            self.keep_large(block);
        }
    }

    fn keep_large(&mut self, block: *mut Block) {
        let mut link = &raw mut self.large;
        let mut before: *mut Block = null_mut();
        // SAFETY: the heap owns the free blocks in the list and `block`. Joined blocks are next to each other.
        unsafe {
            while !(*link).is_null() && *link < block {
                before = *link;
                link = &raw mut (*before).next;
            }
            (*block).next = *link;
            *link = block;
            join_with_next(block);
            if !before.is_null() {
                join_with_next(before);
            }
        }
    }

    /// # Safety
    /// `start` came from `allocate` or `resize` of this heap, and nothing uses it any more.
    pub unsafe fn free(&mut self, start: *mut u8) {
        let block = start.cast::<Block>().wrapping_sub(1);
        // SAFETY: the header is in front of the memory that the caller gives back.
        let bytes = unsafe { (*block).bytes };
        if bytes > LARGEST_SMALL {
            return self.keep_large(block);
        }
        let list = &mut self.small[bytes / ALIGNMENT];
        // SAFETY: as above.
        unsafe { (*block).next = *list };
        *list = block;
    }

    /// # Safety
    /// `start` came from `allocate` or `resize` of this heap. If the result is not null, `start` is no longer valid.
    pub unsafe fn resize(&mut self, start: *mut u8, bytes: usize) -> *mut u8 {
        // SAFETY: the header is in front of the memory.
        let room = unsafe { (*start.cast::<Block>().wrapping_sub(1)).bytes } - HEADER;
        if bytes <= room {
            return start;
        }
        let new = self.allocate(bytes);
        if !new.is_null() {
            // SAFETY: the new memory is larger, and the two do not overlap. The caller gives `start` up.
            unsafe {
                new.copy_from_nonoverlapping(start, room);
                self.free(start);
            }
        }
        new
    }
}

/// # Safety
/// The heap owns `block`, which has more than `bytes` and room for a header after them.
unsafe fn split(block: *mut Block, bytes: usize) -> *mut Block {
    let rest = block.wrapping_byte_add(bytes);
    // SAFETY: passed on to the caller.
    unsafe {
        rest.write(Block { bytes: (*block).bytes - bytes, next: null_mut() });
        (*block).bytes = bytes;
    }
    rest
}

/// # Safety
/// `block` is in the list of large free blocks.
unsafe fn join_with_next(block: *mut Block) {
    // SAFETY: passed on to the caller, and the next one is in the list too.
    unsafe {
        let next = (*block).next;
        if next == block.wrapping_byte_add((*block).bytes) {
            (*block).bytes += (*next).bytes;
            (*block).next = (*next).next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use testkit::Rng;

    struct Arena {
        memory: Vec<u128>,
        used: usize,
    }

    // SAFETY: each call returns the next part of the memory, which never moves.
    unsafe impl Source for Arena {
        fn more(&mut self, bytes: usize) -> Option<NonNull<u8>> {
            let start = self.used;
            self.used = start.checked_add(bytes).filter(|&end| end <= self.memory.len() * 16)?;
            NonNull::new(self.memory.as_mut_ptr().cast::<u8>().wrapping_add(start))
        }
    }

    fn fill(start: usize, len: usize, value: u8) {
        // SAFETY: the test owns the block.
        unsafe { core::ptr::with_exposed_provenance_mut::<u8>(start).write_bytes(value, len) };
    }

    fn holds(start: usize, len: usize, value: u8) -> bool {
        // SAFETY: the test owns the block.
        unsafe { core::slice::from_raw_parts(core::ptr::with_exposed_provenance::<u8>(start), len) }
            .iter()
            .all(|&byte| byte == value)
    }

    #[test]
    fn keeps_blocks_apart_and_uses_memory_again() {
        const BYTES: usize = 16 << 20;
        let mut heap = Heap::new(Arena { memory: vec![0; BYTES / 16], used: 0 });
        let mut random = Rng::new(5);
        let mut blocks: BTreeMap<usize, (usize, u8)> = BTreeMap::new();
        let mut most_used = 0;
        for turn in 0..200_000u32 {
            let value = turn as u8;
            let limit = if random.below(8) == 0 { 40_000 } else { 700 };
            let len = random.below(limit);
            if blocks.len() > 300 || random.below(3) == 0 && !blocks.is_empty() {
                let start = *blocks.range(..).nth(random.below(blocks.len() as u32)).unwrap().0;
                let (old, old_value) = blocks.remove(&start).unwrap();
                assert!(holds(start, old, old_value));
                let pointer = core::ptr::with_exposed_provenance_mut::<u8>(start);
                if random.below(2) == 0 {
                    // SAFETY: the block came from this heap and is not used after this.
                    unsafe { heap.free(pointer) };
                    continue;
                }
                // SAFETY: as above.
                let new = unsafe { heap.resize(pointer, len) }.expose_provenance();
                assert!(new != 0 && holds(new, old.min(len), old_value));
                fill(new, len, value);
                blocks.insert(new, (len, value));
                continue;
            }
            let start = heap.allocate(len).expose_provenance();
            assert!(start != 0 && start.is_multiple_of(ALIGNMENT));
            let before = blocks.range(..=start).next_back();
            assert!(before.is_none_or(|(before, (len, _))| before + len <= start));
            assert!(blocks.range(start..).next().is_none_or(|(after, _)| start + len <= *after));
            fill(start, len, value);
            blocks.insert(start, (len, value));
            most_used = most_used.max(blocks.values().map(|(len, _)| len + HEADER + ALIGNMENT).sum());
        }
        assert!(heap.source.used < most_used * 2, "{} bytes for {most_used}", heap.source.used);
        assert!(heap.allocate(BYTES).is_null() && heap.allocate(usize::MAX).is_null());
        assert!(blocks.iter().all(|(&start, &(len, value))| holds(start, len, value)));
    }
}
