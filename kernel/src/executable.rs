use core::cell::UnsafeCell;

/// The kernel's only memory that can be both written and run. It belongs in the section `.jitexec`, which stays
/// writable when the rest of the code is locked.
#[repr(C, align(64))]
pub struct Area<const SIZE: usize>(UnsafeCell<[u8; SIZE]>);

// SAFETY: writing needs a `&mut Code`, and the lock of whoever owns the area gives that out once at a time.
unsafe impl<const SIZE: usize> Sync for Area<SIZE> {}

impl<const SIZE: usize> Area<SIZE> {
    pub const fn new() -> Self {
        Self(UnsafeCell::new([0; SIZE]))
    }

    pub fn start(&self) -> *mut u8 {
        self.0.get().cast()
    }

    /// # Safety
    /// Nothing else writes to the range or runs it meanwhile.
    pub unsafe fn write(&self, at: usize, bytes: &[u8]) -> Option<()> {
        (at.checked_add(bytes.len())? <= SIZE).then_some(())?;
        // SAFETY: the range is inside the area, and passed on to the caller.
        unsafe { self.start().add(at).copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
        Some(())
    }
}
