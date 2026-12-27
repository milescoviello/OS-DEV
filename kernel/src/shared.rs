use core::ops::{Deref, Range};

use crate::memory::map_device;
#[cfg(not(test))]
use crate::memory::{PAGE, frames, window};

/// A device reads and writes this too, so every access is one real load or store.
pub struct Shared {
    start: *mut u8,
    len: usize,
}

// SAFETY: the memory stays mapped on every CPU, and each access is one read or write.
unsafe impl Send for Shared {}
// SAFETY: as above.
unsafe impl Sync for Shared {}

pub trait Word: Copy {}
impl Word for u8 {}
impl Word for u16 {}
impl Word for u32 {}
impl Word for u64 {}

impl Shared {
    /// # Safety
    /// The caller owns the device whose registers are in `range`, and no access to them can corrupt memory.
    pub unsafe fn registers(range: Range<u64>) -> Self {
        let len = (range.end - range.start) as usize;
        // SAFETY: passed on to the caller.
        Self { start: unsafe { map_device(range) }, len }
    }

    /// # Safety
    /// The memory from `start` stays for as long as the kernel runs, and only this value uses it.
    pub const unsafe fn over(start: *mut u8, len: usize) -> Self {
        Self { start, len }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    fn at<T>(&self, offset: usize, count: usize) -> *mut T {
        let size = count * size_of::<T>();
        assert!(offset <= self.len && size <= self.len - offset, "{size} bytes at {offset} of {}", self.len);
        let place = self.start.wrapping_add(offset).cast::<T>();
        assert!(place.is_aligned(), "{offset} is not a place for {} bytes", size_of::<T>());
        place
    }

    pub fn read<T: Word>(&self, offset: usize) -> T {
        // SAFETY: `at` checked the place, and every value of a `Word` is valid.
        unsafe { self.at::<T>(offset, 1).read_volatile() }
    }

    pub fn write<T: Word>(&self, offset: usize, value: T) {
        // SAFETY: `at` checked the place.
        unsafe { self.at::<T>(offset, 1).write_volatile(value) }
    }

    pub fn copy_from(&self, offset: usize, bytes: &[u8]) {
        // SAFETY: `at` checked the place, and nobody has a reference to memory that a device shares.
        unsafe { self.at::<u8>(offset, bytes.len()).copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
    }

    pub fn copy_to(&self, offset: usize, bytes: &mut [u8]) {
        // SAFETY: as in `copy_from`.
        unsafe { self.at::<u8>(offset, bytes.len()).copy_to_nonoverlapping(bytes.as_mut_ptr(), bytes.len()) };
    }
}

/// Never given back, because a device that stopped answering can still write.
pub struct Buffer {
    memory: Shared,
    address: u64,
}

impl Buffer {
    #[cfg(not(test))]
    pub fn new(len: usize) -> Option<Self> {
        let address = frames::zeroed_run((len as u64).div_ceil(PAGE))?;
        Some(Self { memory: Shared { start: window(address), len }, address })
    }

    /// Starts at a multiple of its size, which is a power of two.
    #[cfg(not(test))]
    pub fn aligned(len: usize) -> Option<Self> {
        let address = frames::aligned_run((len as u64).div_ceil(PAGE))?;
        Some(Self { memory: Shared { start: window(address), len }, address })
    }

    #[cfg(test)]
    pub fn aligned(len: usize) -> Option<Self> {
        Self::new(len)
    }

    #[cfg(test)]
    pub fn new(len: usize) -> Option<Self> {
        let start = Box::leak(vec![0u64; len.div_ceil(8)].into_boxed_slice()).as_mut_ptr().cast();
        Some(Self { memory: Shared { start, len }, address: start.expose_provenance() as u64 })
    }

    pub fn is_below_4_gib(&self) -> bool {
        self.address + self.memory.len as u64 <= 1 << 32
    }

    pub fn address(&self) -> u64 {
        self.address
    }
}

impl Deref for Buffer {
    type Target = Shared;

    fn deref(&self) -> &Shared {
        &self.memory
    }
}
