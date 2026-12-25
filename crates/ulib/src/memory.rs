use alloc::vec;
use alloc::vec::Vec;
use core::ops::Range;
use core::ptr::with_exposed_provenance_mut;
use core::slice::{from_raw_parts, from_raw_parts_mut};
use core::sync::atomic::AtomicU32;

use crate::bindings::*;
use crate::calls::{ask, call};
use crate::files::with_name;

pub struct Mapping {
    start: u64,
    len: usize,
}

pub const READ: u32 = 1;
pub const WRITE: u32 = 2;
pub const EXECUTE: u32 = 4;

pub const FORGET: u32 = 4;
pub const COLD: u32 = 20;
pub const PAGE_OUT: u32 = 21;
pub const JOIN_PAGES: u32 = 25;

impl Mapping {
    fn at(start: i64, len: usize) -> Option<Self> {
        (start > 0).then_some(Self { start: start.cast_unsigned(), len })
    }

    pub fn new(len: usize) -> Option<Self> {
        Self::at(ask(SYS_mmap, [len as u64]), len)
    }

    pub fn shared(name: &[u8], len: usize) -> Option<Self> {
        // SAFETY: the kernel only reads the name.
        Self::at(with_name(name, |name| unsafe { call(SYS_shm_open, [name, len as u64, 0, 0, 0, 0]) })?, len)
    }

    pub fn of_file(name: &[u8], len: usize, is_shared: bool) -> Option<Self> {
        // SAFETY: the kernel only reads the name.
        let map = |name| unsafe { call(SYS_mmap_file, [name, len as u64, is_shared.into(), 0, 0, 0]) };
        Self::at(with_name(name, map)?, len)
    }

    pub fn huge(len: usize) -> Option<Self> {
        Self::at(ask(SYS_mmap_huge, [len as u64]), len)
    }

    pub fn mirrored(len: usize) -> Option<Self> {
        Self::at(ask(SYS_ringbuf, [len as u64]), 2 * len)
    }

    pub fn segment(id: i32, len: usize) -> Option<Self> {
        Self::at(ask(SYS_shmat, [i64::from(id).cast_unsigned()]), len)
    }

    pub fn leave_segment(self) -> bool {
        ask(SYS_shmdt, [self.start]) >= 0
    }

    pub fn advise(&self, advice: u32) -> Option<u64> {
        u64::try_from(ask(SYS_madvise, [self.start, self.len as u64, advice.into()])).ok()
    }

    pub fn save(&self) -> bool {
        ask(SYS_msync, [self.start, self.len as u64]) >= 0
    }

    pub fn swap_out(&self) -> Option<u64> {
        u64::try_from(ask(SYS_swapout, [self.start, self.len as u64])).ok()
    }

    pub fn lock(&self) -> bool {
        ask(SYS_mlock, [self.start, self.len as u64]) >= 0
    }

    pub fn present_pages(&self) -> Vec<bool> {
        const PAGE: usize = 4096;
        let mut pages = vec![0_u8; self.len.div_ceil(PAGE)];
        let start = pages.as_mut_ptr().expose_provenance() as u64;
        // SAFETY: the kernel writes one byte for each page.
        unsafe { call(SYS_mincore, [self.start, self.len as u64, start, 0, 0, 0]) };
        pages.into_iter().map(|page| page & 1 != 0).collect()
    }

    pub fn start(&self) -> u64 {
        self.start
    }

    pub fn bytes(&self) -> &[u8] {
        // SAFETY: the kernel mapped this many bytes for this value.
        unsafe { from_raw_parts(with_exposed_provenance_mut(self.start as usize), self.len) }
    }

    pub fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as in `bytes`.
        unsafe { from_raw_parts_mut(with_exposed_provenance_mut(self.start as usize), self.len) }
    }

    /// Other processes may use the same memory at the same time.
    pub fn word(&self) -> &AtomicU32 {
        // SAFETY: as in `bytes`, and a page is aligned.
        unsafe { AtomicU32::from_ptr(with_exposed_provenance_mut(self.start as usize)) }
    }

    pub fn protect(&self, rights: u32) -> bool {
        ask(SYS_mprotect, [self.start, self.len as u64, rights.into()]) >= 0
    }

    pub fn protect_part(&self, part: Range<usize>, rights: u32) -> bool {
        part.start <= part.end
            && part.end <= self.len
            && ask(SYS_mprotect, [self.start + part.start as u64, part.len() as u64, rights.into()]) >= 0
    }

    pub fn seal(&self) -> bool {
        ask(SYS_mseal, [self.start, self.len as u64]) > 0
    }

    pub fn unmap(self) -> Result<(), Self> {
        if ask(SYS_munmap, [self.start, self.len as u64]) >= 0 { Ok(()) } else { Err(self) }
    }

    pub fn resize(self, len: usize, flags: u32) -> Result<Self, Self> {
        let start = ask(SYS_mremap, [self.start, self.len as u64, len as u64, flags.into()]);
        Self::at(start, len).ok_or(self)
    }

    pub fn wait_for_supplier(&self) -> bool {
        ask(SYS_uffd_register, [self.start, self.len as u64]) >= 0
    }
}

pub fn wanted_address() -> Option<u64> {
    u64::try_from(ask(SYS_uffd_read, [])).ok().filter(|&address| address > 0)
}

pub fn supply(address: u64, content: &[u8]) -> bool {
    // SAFETY: the kernel reads the content, and only fills in pages that wait for it.
    unsafe { call(SYS_uffd_copy, [address, content.as_ptr().addr() as u64, content.len() as u64, 0, 0, 0]) >= 0 }
}

pub fn wait_on(word: &AtomicU32, value: u32, ms: i64) -> bool {
    const WAIT: u64 = 0;
    ask(SYS_futex, [word.as_ptr().addr() as u64, WAIT, value.into(), ms.cast_unsigned()]) == 0
}

pub fn wake(word: &AtomicU32, count: u32) -> i64 {
    const WAKE: u64 = 1;
    ask(SYS_futex, [word.as_ptr().addr() as u64, WAKE, count.into()])
}
