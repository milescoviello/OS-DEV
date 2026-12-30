use alloc::vec::Vec;
use core::arch::x86_64::_mm_clflush;
use core::ops::Range;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering::*};

use super::{recent, serial};
use crate::log;
use crate::memory::frames;
use crate::memory::{PAGE, window};
use crate::once::Once;

const SIZE: u64 = 256 * 1024;
const TEXT: usize = SIZE as usize - size_of::<Header>();
const MAGIC: [u32; 3] = [0x5644_534F, 0x5453_414C, 0x474F_4C2D];
const RUNS: u32 = 0x5255_4E53;
const SAID_GOODBYE: u32 = 0x4259_4521;
const GAVE_UP: u32 = 0x4741_5645;
const MOST_WRITTEN: u32 = 1 << 30;

/// The memory keeps its content through a restart, but the caches do not, so all of it is flushed line by line.
#[repr(C, align(64))]
struct Header {
    magic: [AtomicU32; 3],
    state: AtomicU32,
    written: AtomicU32,
}

static HEADER: AtomicPtr<Header> = AtomicPtr::new(core::ptr::null_mut());
static BEFORE: Once<Option<Vec<u8>>> = Once::new();
static HAS_GIVEN_UP_BEFORE: AtomicBool = AtomicBool::new(false);

/// The end of the memory is the same place after each restart, and the boot loader works in the lower part.
fn place(memory: &[Range<u64>]) -> Option<Range<u64>> {
    let largest = memory.iter().filter(|range| range.end - range.start >= 4 * SIZE).max_by_key(|range| range.end)?;
    let end = largest.end / PAGE * PAGE;
    Some(end - SIZE..end)
}

fn header() -> Option<&'static Header> {
    // SAFETY: `start` sets it to memory that nobody else has, and all fields can have any value.
    unsafe { HEADER.load(Acquire).as_ref() }
}

fn text(header: &Header, at: usize) -> *mut u8 {
    core::ptr::from_ref(header).cast_mut().cast::<u8>().wrapping_add(size_of::<Header>() + at % TEXT)
}

impl Header {
    fn is_of_a_kernel(&self) -> bool {
        self.magic.each_ref().map(|part| part.load(Relaxed)) == MAGIC && self.written.load(Relaxed) < MOST_WRITTEN
    }

    fn flush(&self) {
        // SAFETY: this only writes back what the cache has.
        unsafe { _mm_clflush(core::ptr::from_ref(self).cast()) };
    }

    fn read(&self) -> Option<Vec<u8>> {
        let end = self.written.load(Relaxed) as usize;
        let len = end.min(TEXT);
        let mut found = Vec::new();
        found.try_reserve_exact(len).ok()?;
        // SAFETY: `text` stays inside of the ring.
        found.extend((end - len..end).map(|at| unsafe { text(self, at).read_volatile() }));
        Some(found)
    }
}

/// # Safety
/// Only this function gets these frames, and they are mapped in the window.
pub unsafe fn start(place: &Range<u64>) {
    let new = window::<Header>(place.start);
    // SAFETY: passed on to the caller.
    let header = unsafe { &*new };
    let state = header.state.load(Relaxed);
    HAS_GIVEN_UP_BEFORE.store(header.is_of_a_kernel() && state == GAVE_UP, Relaxed);
    let ended_silently = header.is_of_a_kernel() && matches!(state, RUNS | GAVE_UP);
    BEFORE.get(|| if ended_silently { header.read() } else { None });
    header.written.store(0, Relaxed);
    header.state.store(RUNS, Relaxed);
    header.magic.iter().zip(MAGIC).for_each(|(place, part)| place.store(part, Relaxed));
    header.flush();
    HEADER.store(new, Release);
    recent(TEXT).for_each(keep);
    if let Some(log) = BEFORE.done().and_then(Option::as_ref) {
        log!("[last] the kernel before this one ended without a goodbye. The end of its log, from /proc/last_log:");
        let start = log
            .iter()
            .rev()
            .enumerate()
            .filter(|(_, byte)| **byte == b'\n')
            .nth(SHOWN)
            .map_or(0, |(at, _)| log.len() - at);
        log[start..].split(|&byte| byte == b'\n').for_each(|line| log!("[last]   {}", line.escape_ascii()));
        serial::send_all_now();
    }
}

const SHOWN: usize = 12;

pub fn keep(byte: u8) {
    let Some(header) = header() else { return };
    let at = header.written.fetch_add(1, Relaxed) as usize;
    // SAFETY: `text` stays inside of the ring, and only the log writes to it.
    unsafe { text(header, at).write_volatile(byte) };
    if byte == b'\n' || (size_of::<Header>() + at % TEXT) % 64 == 63 {
        // SAFETY: as in `flush`.
        unsafe { _mm_clflush(text(header, at)) };
        header.flush();
    }
}

fn end_with(state: u32) {
    if let Some(header) = header() {
        header.state.store(state, Relaxed);
        header.flush();
    }
}

pub fn say_goodbye() {
    end_with(SAID_GOODBYE);
}

pub fn give_up() {
    end_with(GAVE_UP);
}

pub fn has_given_up_before() -> bool {
    HAS_GIVEN_UP_BEFORE.load(Relaxed)
}

pub fn of_the_kernel_before() -> &'static [u8] {
    BEFORE.done().and_then(Option::as_ref).map_or(&[], Vec::as_slice)
}

pub fn reserve(memory: &[Range<u64>]) -> Option<Range<u64>> {
    let place = place(memory)?;
    frames::keep(&place);
    Some(place)
}
