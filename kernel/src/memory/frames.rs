use core::ffi::c_int;
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};

use capi::export;

use super::tables::HUGE_PAGE;
use super::{PAGE, window};
use crate::bindings::{multiboot_info, multiboot_mmap_entry};
use crate::lock::Lock;
use crate::log;

const HAS_MEMORY_MAP: u32 = 1 << 6;
const USABLE: u32 = 1;
const FIRST_MEGABYTE: u64 = 1 << 20;
const WORD: u64 = 64;

const COUNTED: usize = 1 << 22;
const PINNED: u8 = u8::MAX;

static FRAMES: Lock<Frames> = Lock::new(Frames { used: &mut [], total: 0, free: 0, ram: 0, next: 0 });
static SHARERS: [AtomicU8; COUNTED] = [const { AtomicU8::new(0) }; COUNTED];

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

    /// Takes over a reference that the caller has.
    pub fn from_address(address: u64) -> Self {
        Self(address)
    }

    /// One more user of a frame that is already in use.
    pub fn shared(address: u64) -> Option<Self> {
        is_counted(address).then(|| {
            share(address);
            Self(address)
        })
    }

    pub fn address(&self) -> u64 {
        self.0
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
    SHARERS.get((address / PAGE) as usize)
}

pub fn is_counted(address: u64) -> bool {
    sharers(address).is_some()
}

pub fn share(address: u64) {
    static IS_REPORTED: AtomicBool = AtomicBool::new(false);
    let Some(sharers) = sharers(address) else { return };
    let guard = FRAMES.lock();
    let count = sharers.load(Relaxed);
    sharers.store(count.saturating_add(1), Relaxed);
    drop(guard);
    if count == PINNED && !IS_REPORTED.swap(true, Relaxed) {
        log!("[pmm] frame {address:x} has {PINNED}+ sharers: its count is pinned and it will not be freed");
    }
}

pub fn release(address: u64) {
    let mut frames = FRAMES.lock();
    if let Some(sharers) = sharers(address) {
        let count = sharers.load(Relaxed);
        if count != 0 {
            sharers.store(if count == PINNED { PINNED } else { count - 1 }, Relaxed);
            return;
        }
    }
    frames.give(address / PAGE);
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

pub fn zeroed_run(len: u64) -> Option<u64> {
    let address = FRAMES.lock().take_run(len, 1)? * PAGE;
    // SAFETY: nobody else knows about these frames yet.
    unsafe { window::<u8>(address).write_bytes(0, (len * PAGE) as usize) };
    Some(address)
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

/// # Safety
/// `info` is the boot loader's information.
unsafe fn usable_memory(info: *const multiboot_info) -> impl Iterator<Item = core::ops::Range<u64>> + Clone {
    // SAFETY: the caller passes the boot loader's structure.
    let info = unsafe { info.read() };
    let has_map = info.flags & HAS_MEMORY_MAP != 0;
    let (mut at, end) = (info.mmap_addr, info.mmap_addr.wrapping_add(info.mmap_length));
    let map = core::iter::from_fn(move || {
        if at >= end {
            return None;
        }
        let entry = core::ptr::with_exposed_provenance::<multiboot_mmap_entry>(at as usize);
        // SAFETY: the boot loader wrote whole entries between the two addresses, which are not aligned.
        let entry = unsafe { entry.read_unaligned() };
        at += entry.size + 4;
        Some((entry.type_, entry.addr..entry.addr + entry.len))
    });
    let mapped = map.filter(|(kind, _)| *kind == USABLE).map(|(_, range)| range);
    let assumed = FIRST_MEGABYTE..FIRST_MEGABYTE + u64::from(info.mem_upper) * 1024;
    mapped.filter(move |_| has_map).chain((!has_map).then_some(assumed))
}

/// # Safety
/// `info` is the boot loader's information, and the memory after `reserved_end` is not in use yet.
unsafe fn start(info: *const multiboot_info, reserved_end: *mut u8) {
    // SAFETY: passed on to the caller.
    let memory = unsafe { usable_memory(info) };
    let total = memory.clone().map(|range| range.end / PAGE).max().unwrap_or(0);
    let start = reserved_end.map_addr(|end| end.next_multiple_of(PAGE as usize));
    // SAFETY: the memory after the kernel's image is mapped and free, and the map marks it as used below.
    let used = unsafe { core::slice::from_raw_parts_mut(start.cast::<u64>(), total.div_ceil(WORD) as usize) };
    let end = start.addr() + size_of_val(used) - super::KERNEL_IMAGE;
    let mut frames = Frames::new(used, total);
    for range in memory {
        for frame in range.start.div_ceil(PAGE)..range.end / PAGE {
            frames.give(frame);
        }
    }
    frames.ram = frames.free;
    (0..(end as u64).div_ceil(PAGE)).for_each(|frame| frames.take(frame));
    *FRAMES.lock() = frames;
}

export! {
    fn pmm_alloc_frame() -> u64 { Frame::new().map_or(0, Frame::into_address) }
    fn pmm_free_frame(address: u64) { release(address) }
    fn pmm_alloc_contiguous(len: u64, align: u64) -> u64 {
        if len == 0 { 0 } else { FRAMES.lock().take_run(len, align.max(1)).map_or(0, |frame| frame * PAGE) }
    }
    fn pmm_free_contiguous(address: u64, len: u64) { release_run(address, len) }
    fn pmm_addref(address: u64) { share(address) }
    fn pmm_refcount(address: u64) -> c_int { sharers(address).map_or(0, |sharers| sharers.load(Relaxed)).into() }
    fn pmm_refcountable(address: u64) -> c_int { is_counted(address).into() }
    fn pmm_total_bytes() -> u64 { bytes_of_ram() }
    fn pmm_free_bytes() -> u64 { bytes_free() }
    fn pmm_init(info: u64) {
        unsafe extern "C" {
            static mut kernel_end: u8;
        }
        // SAFETY: the start-up code passes the boot loader's structure, and nothing uses the memory behind the image.
        unsafe { start(core::ptr::with_exposed_provenance(info as usize), &raw mut kernel_end) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::{Fold, Recording, Rng};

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
