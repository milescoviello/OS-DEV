use alloc::collections::VecDeque;

/// Grows with what is in it: most connections carry a few hundred bytes, and room for all of them would take 16 MB.
pub struct Ring<const ROOM: usize>(VecDeque<u8>);

impl<const ROOM: usize> Ring<ROOM> {
    pub const fn new() -> Self {
        Self(VecDeque::new())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn room(&self) -> usize {
        ROOM - self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Takes as much as fits. Without memory nothing fits.
    pub fn put(&mut self, bytes: &[u8]) -> usize {
        let len = bytes.len().min(self.room());
        if self.0.try_reserve(len).is_err() {
            return 0;
        }
        self.0.extend(&bytes[..len]);
        len
    }

    /// # Safety
    /// `out` has room for `most` bytes.
    pub unsafe fn take(&mut self, out: *mut u8, most: usize) -> usize {
        // SAFETY: passed on to the caller.
        let len = unsafe { self.copy(out, most) };
        self.0.drain(..len);
        len
    }

    /// # Safety
    /// As for `take`.
    pub unsafe fn copy(&self, out: *mut u8, most: usize) -> usize {
        let len = most.min(self.len());
        let (first, second) = self.0.as_slices();
        let first = &first[..first.len().min(len)];
        let second = &second[..len - first.len()];
        // SAFETY: passed on to the caller. The memory of the ring is the kernel's own.
        unsafe {
            out.copy_from_nonoverlapping(first.as_ptr(), first.len());
            out.add(first.len()).copy_from_nonoverlapping(second.as_ptr(), second.len());
        }
        len
    }

    /// Returns how many bytes went from the front of this ring to the end of `to`.
    pub fn copy_to(&self, to: &mut Self, most: usize) -> usize {
        let len = most.min(self.len()).min(to.room());
        if to.0.try_reserve(len).is_err() {
            return 0;
        }
        to.0.extend(self.0.iter().take(len));
        len
    }

    pub fn skip(&mut self, len: usize) {
        self.0.drain(..len);
    }
}
