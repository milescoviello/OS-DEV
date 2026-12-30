use super::tables::HUGE_PAGE;
use super::{PAGE, early, window};
use disk::sparse::Table;

use crate::lock::Lock;
use crate::log;
use crate::once::Once;
use core::ops::Range;
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};

const WORD: u64 = 64;

const PINNED: u8 = u8::MAX;

static FRAMES: Lock<Frames> = Lock::new(Frames { used: &mut [], total: 0, free: 0, ram: 0, next: 0 });
static SHARERS: Once<&[AtomicU8]> = Once::new();

struct Frames {
    used: &'static mut [u64],
    total: u64,
    free: u64,
    ram: u64,
    next: u64,
}

impl Frames {
    fn new(used: &'static mut [u64], total: u64) -> Self {
        used.fill(u64::MAX);
        Self { used, total, free: 0, ram: 0, next: 0 }
    }

    fn is_used(&self, frame: u64) -> bool {
        self.used[(frame / WORD) as usize] >> (frame % WORD) & 1 != 0
    }

    fn take(&mut self, frame: u64) {
        if frame < self.total && !self.is_used(frame) {
            self.used[(frame / WORD) as usize] |= 1 << (frame % WORD);
            self.free -= 1;
        }
    }

    fn give(&mut self, frame: u64) {
        if frame < self.total && self.is_used(frame) {
            self.used[(frame / WORD) as usize] &= !(1 << (frame % WORD));
            self.free += 1;
            self.next = self.next.min(frame);
        }
    }

    fn first_free(&self, mut from: u64, to: u64) -> Option<u64> {
        while from < to {
            let free = !self.used[(from / WORD) as usize] >> (from % WORD);
            if free != 0 {
                return Some(from + u64::from(free.trailing_zeros())).filter(|&frame| frame < to);
            }
            from = (from / WORD + 1) * WORD;
        }
        None
    }

    fn take_one(&mut self) -> Option<u64> {
        let frame = self.first_free(self.next, self.total).or_else(|| self.first_free(0, self.next))?;
        self.take(frame);
        self.next = frame + 1;
        Some(frame)
    }

    fn take_from(&mut self, start: u64) -> Option<u64> {
        let frame = self.first_free(self.next.max(start), self.total).or_else(|| self.first_free(start, self.total))?;
        self.take(frame);
        Some(frame)
    }

    fn take_run(&mut self, len: u64, align: u64) -> Option<u64> {
        let last = self.total.checked_sub(len)?;
        let is_free = |start: &u64| (*start..*start + len).all(|frame| !self.is_used(frame));
        let start = (align..=last).step_by(align as usize).find(is_free)?;
        (start..start + len).for_each(|frame| self.take(frame));
        Some(start)
    }
}

/// Frame 0 is never given out, because the kernel has the first megabyte. So an address of 0 can mean "none".
pub struct Frame(u64);

impl Frame {
    pub fn new() -> Option<Self> {
        FRAMES.lock().take_one().map(|frame| Self(frame * PAGE))
    }

    pub fn zeroed() -> Option<Self> {
        let frame = Self::new()?;
        // SAFETY: nobody else knows about this frame yet.
        unsafe { window::<u8>(frame.0).write_bytes(0, PAGE as usize) };
        Some(frame)
    }

    pub fn zeroed_from(start: u64) -> Option<Self> {
        let frame = Self(FRAMES.lock().take_from(start / PAGE)? * PAGE);
        // SAFETY: as in `zeroed`.
        unsafe { window::<u8>(frame.0).write_bytes(0, PAGE as usize) };
        Some(frame)
    }

    pub fn zeroed_run(len: u64) -> Option<impl Iterator<Item = Self>> {
        let first = zeroed_run(len)?;
        Some((0..len).map(move |index| Self(first + index * PAGE)))
    }

    pub fn shared(address: u64) -> Option<Self> {
        is_counted(address).then(|| {
            share(address);
            Self(address)
        })
    }

    pub fn address(&self) -> u64 {
        self.0
    }

    /// Of a frame that `into_address` let go.
    pub fn from_address(address: u64) -> Self {
        Self(address)
    }

    /// Whoever gets the address gives the frame back with `release`.
    pub fn into_address(self) -> u64 {
        core::mem::ManuallyDrop::new(self).0
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        release(self.0);
    }
}

fn sharers(address: u64) -> Option<&'static AtomicU8> {
    SHARERS.done()?.get((address / PAGE) as usize)
}

pub fn is_counted(address: u64) -> bool {
    sharers(address).is_some()
}

pub fn share(address: u64) {
    share_each([address].into_iter());
}

pub fn share_each(addresses: impl Iterator<Item = u64>) {
    static IS_REPORTED: AtomicBool = AtomicBool::new(false);
    let mut pinned = None;
    {
        let _frames = FRAMES.lock();
        for (address, sharers) in addresses.filter_map(|address| Some((address, sharers(address)?))) {
            let count = sharers.load(Relaxed);
            sharers.store(count.saturating_add(1), Relaxed);
            pinned = pinned.or((count == PINNED).then_some(address));
        }
    }
    if let Some(address) = pinned.filter(|_| !IS_REPORTED.swap(true, Relaxed)) {
        log!("[pmm] frame {address:x} has {PINNED}+ sharers: its count is pinned and it will not be freed");
    }
}

pub fn release(address: u64) {
    release_each([address].into_iter());
}

pub fn release_each(addresses: impl Iterator<Item = u64>) {
    let mut frames = FRAMES.lock();
    for address in addresses {
        match sharers(address).map(|sharers| (sharers, sharers.load(Relaxed))) {
            Some((_, PINNED)) => {}
            Some((sharers, count)) if count != 0 => sharers.store(count - 1, Relaxed),
            _ => frames.give(address / PAGE),
        }
    }
}

pub fn others(address: u64) -> u64 {
    sharers(address).map_or(0, |sharers| sharers.load(Relaxed).into())
}

pub fn has_others(address: u64) -> bool {
    others(address) != 0
}

pub fn huge_run() -> Option<u64> {
    const PAGES: u64 = HUGE_PAGE / PAGE;
    FRAMES.lock().take_run(PAGES, PAGES).map(|frame| frame * PAGE)
}

/// A virtual machine can have a share of some of these frames.
pub fn release_huge(address: u64) {
    release_each((address..address + HUGE_PAGE).step_by(PAGE as usize));
}

pub fn zeroed_run(len: u64) -> Option<u64> {
    let address = FRAMES.lock().take_run(len, 1)? * PAGE;
    // SAFETY: nobody else knows about these frames yet.
    unsafe { window::<u8>(address).write_bytes(0, (len * PAGE) as usize) };
    Some(address)
}

pub fn aligned_run(len: u64) -> Option<u64> {
    FRAMES.lock().take_run(len, len).map(|frame| frame * PAGE)
}

pub fn release_run(address: u64, len: u64) {
    let mut frames = FRAMES.lock();
    (address / PAGE..address / PAGE + len).for_each(|frame| frames.give(frame));
}

pub fn bytes_spanned() -> u64 {
    FRAMES.lock().total * PAGE
}

pub fn bytes_free() -> u64 {
    FRAMES.lock().free * PAGE
}

pub fn bytes_of_ram() -> u64 {
    FRAMES.lock().ram * PAGE
}

#[cfg(test)]
pub fn end_of_image() -> u64 {
    0
}

#[cfg(not(test))]
pub fn end_of_image() -> u64 {
    unsafe extern "C" {
        static kernel_end: u8;
    }
    ((&raw const kernel_end).addr() - super::KERNEL_IMAGE).next_multiple_of(PAGE as usize) as u64
}

/// The boot loader can put its images right behind the kernel.
fn place_outside(kept: &[Range<u64>], mut start: u64, len: u64) -> u64 {
    while let Some(range) = kept.iter().find(|range| range.start < start + len && start < range.end) {
        start = range.end.next_multiple_of(PAGE);
    }
    start
}

pub fn keep(range: &Range<u64>) {
    let mut frames = FRAMES.lock();
    (range.start / PAGE..range.end.div_ceil(PAGE)).for_each(|frame| frames.take(frame));
}

/// # Safety
/// Nothing uses the memory behind the kernel's image yet, except for the ranges that are kept. This CPU is the only one
/// that runs, with the tables of the boot code.
pub unsafe fn start(memory: &[Range<u64>], kept: &[Range<u64>], firmware: &Range<u64>) {
    const MAPPED: u64 = 1 << 30;
    unsafe extern "C" {
        static mut kernel_end: u8;
    }
    let total = memory.iter().chain([firmware]).map(|range| range.end / PAGE).max().unwrap_or(0);
    let words = total.div_ceil(WORD) as usize;
    let map_len = (words * size_of::<u64>()) as u64;
    let len = map_len + total;
    let start = place_outside(kept, end_of_image(), len);
    let end = start + len;
    assert!(end <= MAPPED, "the boot loader's images leave no room for the map of the memory");
    let map = (&raw mut kernel_end).with_addr(super::KERNEL_IMAGE + start as usize);
    // SAFETY: this memory is mapped and free, and the map marks it as used below.
    let used = unsafe { core::slice::from_raw_parts_mut(map.cast::<u64>(), words) };
    // SAFETY: as above, and one byte for each frame comes behind the map.
    let sharers = unsafe {
        let first = map.wrapping_add(map_len as usize);
        first.write_bytes(0, total as usize);
        core::slice::from_raw_parts(first.cast::<AtomicU8>(), total as usize)
    };
    SHARERS.get(|| sharers);
    let mut frames = Frames::new(used, total);
    for range in memory {
        for frame in range.start.div_ceil(PAGE)..range.end / PAGE {
            frames.give(frame);
        }
    }
    frames.ram = frames.free;
    (0..end.div_ceil(PAGE)).for_each(|frame| frames.take(frame));
    for range in kept {
        (range.start / PAGE..range.end.div_ceil(PAGE)).for_each(|frame| frames.take(frame));
        let take_pages = |image: &[u8]| {
            let table = Table::parse(image);
            table.iter().flat_map(Table::entries).for_each(|(_, frame)| frames.take(frame.into()));
        };
        // SAFETY: passed on to the caller. The boot loader or the kernel before this one put an image there.
        if unsafe { early::with(range, take_pages) }.is_none() {
            log!("[pmm] an image of {} MiB is too large to look into", (range.end - range.start) >> 20);
        }
    }
    *FRAMES.lock() = frames;
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::{Fold, Recording, Rng};

    #[test]
    fn the_map_of_the_memory_goes_around_what_is_kept() {
        let kept = [0x40_0000..0x50_0001, 0x10_0000..0x3F_F000];
        assert_eq!(place_outside(&kept, 0x20_0000, 0x1000), 0x3F_F000);
        assert_eq!(place_outside(&kept, 0x20_0000, 0x1001), 0x50_1000);
        assert_eq!(place_outside(&kept, 0x60_0000, 0x1000), 0x60_0000);
        assert_eq!(place_outside(&[], 0x1000, 0x1000), 0x1000);
    }

    #[test]
    fn frames_are_given_out_in_the_order_of_the_c() {
        const TOTAL: u64 = 20_000;
        const RESERVED: u64 = 0x123;
        let used = Box::leak(vec![0; TOTAL.div_ceil(WORD) as usize].into_boxed_slice());
        let mut frames = Frames::new(used, TOTAL);
        (0..0x9F).chain(0x100..TOTAL).for_each(|frame| frames.give(frame));
        (0..RESERVED).for_each(|frame| frames.take(frame));
        let mut recording = Recording::open("frames");
        let mut rng = Rng::new(23);
        let mut taken: Vec<(u64, u64)> = Vec::new();
        for round in 0..20 {
            let mut fold = Fold::default();
            for _ in 0..3000 {
                match rng.below(8) {
                    0..=3 => {
                        let frame = frames.take_one();
                        fold.number(frame.unwrap_or(0) as i64);
                        taken.extend(frame.map(|frame| (frame, 1)));
                    }
                    4 => {
                        let (len, align) = (1 + rng.below(40) as u64, 1 << rng.below(6));
                        let start = frames.take_run(len, align);
                        fold.number(start.unwrap_or(0) as i64);
                        taken.extend(start.map(|start| (start, len)));
                    }
                    _ if taken.is_empty() => {}
                    _ => {
                        let (start, len) = taken.swap_remove(rng.below(taken.len() as u32));
                        (start..start + len).for_each(|frame| frames.give(frame));
                    }
                }
            }
            fold.number(frames.free as i64);
            recording.check_fold(&format!("round {round}"), &mut fold);
        }
        recording.finish();
    }
}
