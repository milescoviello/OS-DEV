use core::alloc::{GlobalAlloc, Layout};
use core::ffi::c_void;
use core::ops::Range;
use core::ptr::{null_mut, with_exposed_provenance_mut};

use capi::export;

use super::PAGE;
use super::frames::{self, Frame};
use super::tables::{NO_EXECUTE, WRITABLE, map, root, translate, unmap};
use crate::lock::Lock;
use crate::log;

const START: usize = 0xFFFF_9000_0000_0000;
const LEAST_GROWTH: usize = 16 * PAGE as usize;
const ALIGN: usize = 16;

const FREE: u32 = 0;
const IN_USE: u32 = 0xA110_C8ED;
const GUARD: usize = 16;
const GUARD_BYTE: u8 = 0xBE;
const FREED_BYTE: u8 = 0xDE;
const MOST_FREED_BYTES: usize = 256;

#[repr(C, align(16))]
struct Block {
    size: usize,
    before: usize,
    state: u32,
    asked: usize,
}

const HEADER: usize = size_of::<Block>();

struct Overflow {
    asked: usize,
    address: usize,
    past_end: usize,
}

/// The blocks lie one behind the other from `start` to `end`, so each one's size says where the next begins.
struct Heap {
    start: usize,
    end: usize,
    /// No free block lies before this one.
    first_free: usize,
    grow: fn(Range<usize>) -> Option<()>,
    overflows: u64,
    checks: u64,
}

impl Heap {
    const fn new(start: usize, grow: fn(Range<usize>) -> Option<()>) -> Self {
        Self { start, end: start, first_free: start, grow, overflows: 0, checks: 0 }
    }

    fn block(&mut self, at: usize) -> &mut Block {
        // SAFETY: `at` comes from this heap's own list, so an initialized header is there, and `&mut self` guards it.
        unsafe { &mut *with_exposed_provenance_mut(at) }
    }

    fn write_block(&mut self, at: usize, block: Block) {
        // SAFETY: the bytes from `at` belong to the heap and to no block that is in use.
        unsafe { with_exposed_provenance_mut::<Block>(at).write(block) };
    }

    fn after(&mut self, at: usize) -> Option<usize> {
        let next = at + HEADER + self.block(at).size;
        (next < self.end).then_some(next)
    }

    fn set_size(&mut self, at: usize, size: usize) {
        self.block(at).size = size;
        if let Some(next) = self.after(at) {
            self.block(next).before = at;
        }
    }

    fn join(&mut self, at: usize, next: usize) {
        let size = self.block(at).size + HEADER + self.block(next).size;
        self.set_size(at, size);
    }

    fn extend(&mut self, needed: usize) -> Option<()> {
        let size = (needed + HEADER).next_multiple_of(PAGE as usize).max(LEAST_GROWTH);
        (self.grow)(self.end..self.end + size)?;
        let (at, mut last) = (self.end, None);
        let mut next = (self.start < self.end).then_some(self.first_free.min(self.end));
        while let Some(at) = next.filter(|&at| at < self.end) {
            last = Some(at);
            next = self.after(at);
        }
        self.write_block(at, Block { size: size - HEADER, before: last.unwrap_or(0), state: FREE, asked: 0 });
        self.end += size;
        match last {
            Some(last) if self.block(last).state == FREE => self.join(last, at),
            _ => {}
        }
        Some(())
    }

    fn first_fit(&mut self, needed: usize) -> Option<usize> {
        let mut next = Some(self.first_free).filter(|&at| at < self.end);
        let mut is_first = true;
        while let Some(at) = next {
            let Block { size, state, .. } = *self.block(at);
            if state == FREE {
                if is_first {
                    self.first_free = at;
                    is_first = false;
                }
                if size >= needed {
                    return Some(at);
                }
            }
            next = self.after(at);
        }
        None
    }

    fn allocate(&mut self, asked: usize) -> Option<usize> {
        let asked = asked.max(1);
        let needed = asked.checked_add(GUARD)?.checked_next_multiple_of(ALIGN)?;
        needed.checked_add(HEADER + LEAST_GROWTH)?;
        let at = match self.first_fit(needed) {
            Some(at) => at,
            None => {
                self.extend(needed)?;
                self.first_fit(needed)?
            }
        };
        let size = self.block(at).size;
        if size >= needed + HEADER + ALIGN {
            let rest = at + HEADER + needed;
            self.write_block(rest, Block { size: size - needed - HEADER, before: at, state: FREE, asked: 0 });
            self.block(at).size = needed;
            self.set_size(rest, size - needed - HEADER);
        }
        let block = self.block(at);
        block.state = IN_USE;
        block.asked = asked;
        let start = at + HEADER;
        // SAFETY: the block has room for the bytes asked for and the guard behind them.
        unsafe { with_exposed_provenance_mut::<u8>(start + asked).write_bytes(GUARD_BYTE, GUARD) };
        Some(start)
    }

    fn check_guard(&mut self, start: usize) -> Option<Overflow> {
        self.checks += 1;
        let asked = self.block(start - HEADER).asked;
        // SAFETY: `allocate` wrote the guard there.
        let guard = unsafe { with_exposed_provenance_mut::<[u8; GUARD]>(start + asked).read() };
        let damaged = guard.iter().position(|&byte| byte != GUARD_BYTE)?;
        self.overflows += 1;
        Some(Overflow { asked, address: start, past_end: damaged + 1 })
    }

    fn free(&mut self, start: usize) -> Option<Overflow> {
        let mut at = start - HEADER;
        if self.block(at).state != IN_USE {
            return None;
        }
        let overflow = self.check_guard(start);
        let Block { size, before, .. } = *self.block(at);
        self.block(at).state = FREE;
        // SAFETY: the block belongs to nobody any more.
        unsafe { with_exposed_provenance_mut::<u8>(start).write_bytes(FREED_BYTE, size.min(MOST_FREED_BYTES)) };
        if let Some(next) = self.after(at)
            && self.block(next).state == FREE
        {
            self.join(at, next);
        }
        if at > self.start && self.block(before).state == FREE {
            self.join(before, at);
            at = before;
        }
        self.first_free = self.first_free.min(at);
        overflow
    }
}

fn map_pages(range: Range<usize>) -> Option<()> {
    let pages = range.step_by(PAGE as usize).map(|page| page as u64);
    for page in pages.clone() {
        let is_mapped = Frame::new().and_then(|frame| {
            map(root(), page, frame.address(), WRITABLE | NO_EXECUTE)?;
            Some(frame.into_address())
        });
        if is_mapped.is_none() {
            for page in pages.take_while(|&mapped| mapped < page) {
                let frame = translate(root(), page);
                unmap(page);
                frame.into_iter().for_each(frames::release);
            }
            return None;
        }
    }
    Some(())
}

static HEAP: Lock<Heap> = Lock::new(Heap::new(START, map_pages));

pub fn allocate(size: usize) -> *mut c_void {
    let start = HEAP.lock().allocate(size);
    start.map_or(null_mut(), with_exposed_provenance_mut)
}

/// # Safety
/// `block` came from `allocate`, or is null, and nobody uses it any more.
pub unsafe fn free(block: *mut c_void) {
    if block.is_null() {
        return;
    }
    let overflow = HEAP.lock().free(block.addr());
    if let Some(Overflow { asked, address, past_end }) = overflow {
        log!(
            "[kasan] heap buffer overflow: {asked}-byte object at {address:#018x} written >= {past_end} byte(s) past \
             end"
        );
    }
}

#[cfg(not(test))]
#[global_allocator]
static GLOBAL: Global = Global;

#[cfg_attr(test, expect(dead_code, reason = "the tests use the host's allocator"))]
struct Global;

// SAFETY: the heap returns distinct blocks aligned to 16 bytes, and larger alignments are refused.
unsafe impl GlobalAlloc for Global {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.align() > ALIGN { null_mut() } else { allocate(layout.size()).cast() }
    }

    unsafe fn dealloc(&self, block: *mut u8, _: Layout) {
        // SAFETY: passed on to the caller.
        unsafe { free(block.cast()) }
    }
}

export! {
    fn kheap_init() {
        let _ = HEAP.lock().extend(1);
    }
    fn kmalloc(size: usize) -> *mut c_void { allocate(size) }
    fn kzalloc(size: usize) -> *mut c_void {
        let block = allocate(size);
        if !block.is_null() {
            // SAFETY: the block has at least `size` bytes.
            unsafe { block.cast::<u8>().write_bytes(0, size) };
        }
        block
    }
}

export! {
    unsafe fn kfree(block: *mut c_void) { free(block) }
    unsafe fn kheap_kasan_stats(overflows: *mut u64, checks: *mut u64) {
        let heap = HEAP.lock();
        overflows.write(heap.overflows);
        checks.write(heap.checks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::{Fold, Recording, Rng};

    const ARENA: usize = 64 << 20;

    fn new_heap() -> Heap {
        let layout = Layout::from_size_align(ARENA, PAGE as usize).expect("a layout");
        // SAFETY: the size is not zero. The arena stays until the test ends.
        let arena = unsafe { std::alloc::alloc_zeroed(layout) };
        let mut heap = Heap::new(arena.expose_provenance(), |_| Some(()));
        heap.extend(1).expect("room");
        heap
    }

    fn fill(start: usize, len: usize, value: u8) {
        // SAFETY: the tests only pass blocks that are in use.
        unsafe { with_exposed_provenance_mut::<u8>(start).write_bytes(value, len) };
    }

    fn is_filled(start: usize, len: usize, value: u8) -> bool {
        // SAFETY: as in `fill`.
        let bytes = unsafe { core::slice::from_raw_parts(with_exposed_provenance_mut::<u8>(start), len) };
        bytes.iter().all(|&byte| byte == value)
    }

    #[test]
    fn blocks_lie_where_the_c_heap_put_them() {
        let mut recording = Recording::open("heap");
        let mut heap = new_heap();
        let mut rng = Rng::new(17);
        let mut live: Vec<(usize, usize, u8)> = Vec::new();
        for round in 0..20 {
            let mut fold = Fold::default();
            for _ in 0..5000 {
                if live.is_empty() || live.len() < 1000 && rng.below(2) == 0 {
                    let len = if rng.below(50) == 0 { rng.below(70000) } else { rng.below(1024) };
                    let start = heap.allocate(len).expect("room");
                    let value = rng.byte();
                    fill(start, len, value);
                    live.push((start, len, value));
                    fold.number((start - heap.start) as i64);
                } else {
                    let (start, len, value) = live.swap_remove(rng.below(live.len() as u32));
                    assert!(is_filled(start, len, value), "another block changed this one");
                    assert!(heap.free(start).is_none());
                }
            }
            fold.number((heap.end - heap.start) as i64);
            recording.check_fold(&format!("round {round}"), &mut fold);
        }
        recording.finish();
        live.into_iter().for_each(|(start, ..)| assert!(heap.free(start).is_none()));
        let (start, all) = (heap.start, heap.end - heap.start - HEADER);
        assert_eq!(heap.block(start).size, all, "the free blocks did not join");
    }

    #[test]
    fn a_write_past_the_end_is_found_when_the_block_is_freed() {
        let mut heap = new_heap();
        let start = heap.allocate(10).expect("room");
        fill(start, 13, 1);
        let overflow = heap.free(start).expect("the overflow");
        assert_eq!((overflow.asked, overflow.past_end), (10, 1));
        assert!(heap.free(start).is_none(), "a second free does nothing");
        assert_eq!((heap.overflows, heap.checks), (1, 1));
    }

    #[test]
    fn a_size_that_overflows_is_refused() {
        let mut heap = new_heap();
        assert!([usize::MAX, usize::MAX - 100].into_iter().all(|size| heap.allocate(size).is_none()));
    }
}
