use core::ffi::{CStr, c_char, c_int};

pub fn length(len: Option<usize>) -> c_int {
    len.map_or(-1, |len| len as c_int)
}

/// # Safety
/// `text` points to a C string that nobody changes for `'a`.
pub unsafe fn text<'a>(text: *const c_char) -> &'a [u8] {
    // SAFETY: passed on to the caller.
    unsafe { CStr::from_ptr(text) }.to_bytes()
}

/// # Safety
/// `len` is negative or zero, or `bytes` points to that many readable bytes that nobody changes for `'a`.
pub unsafe fn bytes<'a>(bytes: *const c_char, len: i32) -> &'a [u8] {
    match usize::try_from(len) {
        // SAFETY: passed on to the caller.
        Ok(len @ 1..) => unsafe { core::slice::from_raw_parts(bytes.cast(), len) },
        _ => &[],
    }
}

pub struct Buffer<'a> {
    bytes: &'a mut [u8],
}

impl<'a> Buffer<'a> {
    /// # Safety
    /// `size` is negative or zero, or `start` points to that many bytes that nobody else uses for `'a`.
    pub unsafe fn new(start: *mut c_char, size: i32) -> Self {
        let bytes: &mut [u8] = match usize::try_from(size) {
            // SAFETY: passed on to the caller. Any byte value is valid, and callers only write.
            Ok(size @ 1..) => unsafe {
                start.write_bytes(0, size);
                core::slice::from_raw_parts_mut(start.cast(), size)
            },
            _ => &mut [],
        };
        Self { bytes }
    }

    pub fn room(&self) -> usize {
        self.bytes.len().saturating_sub(1)
    }

    pub fn text_mut(&mut self) -> &mut [u8] {
        let room = self.room();
        &mut self.bytes[..room]
    }

    pub fn end_at(self, len: usize) {
        if let Some(end) = self.bytes.get_mut(len) {
            *end = 0;
        }
    }

    pub fn set(mut self, text: &[u8]) {
        let len = text.len().min(self.room());
        self.text_mut()[..len].copy_from_slice(&text[..len]);
        self.end_at(len);
    }
}

/// # Safety
/// `len` is zero, or `start` points to that many readable bytes that nobody changes for `'a`.
pub unsafe fn slice<'a>(start: *const u8, len: usize) -> &'a [u8] {
    if len == 0 {
        return &[];
    }
    // SAFETY: passed on to the caller.
    unsafe { core::slice::from_raw_parts(start, len) }
}

/// # Safety
/// `start` points to `N` readable bytes that nobody changes for `'a`.
pub unsafe fn array<'a, const N: usize>(start: *const u8) -> &'a [u8; N] {
    // SAFETY: passed on to the caller. A byte array has no alignment.
    unsafe { &*start.cast() }
}

/// # Safety
/// `len` is zero, or both pointers have that many bytes, and nobody else uses the ones at `to` for `'a`.
pub unsafe fn copied<'a>(from: *const u8, to: *mut u8, len: usize) -> &'a mut [u8] {
    if len == 0 {
        return &mut [];
    }
    // SAFETY: passed on to the caller. `copy` allows overlap.
    unsafe {
        core::ptr::copy(from, to, len);
        core::slice::from_raw_parts_mut(to, len)
    }
}

/// # Safety
/// `len` is zero, or `start` points to that many bytes that nobody else uses for `'a`.
pub unsafe fn zeroed<'a>(start: *mut u8, len: usize) -> &'a mut [u8] {
    if len == 0 {
        return &mut [];
    }
    // SAFETY: passed on to the caller.
    unsafe {
        start.write_bytes(0, len);
        core::slice::from_raw_parts_mut(start, len)
    }
}

/// # Safety
/// `len` is zero, or `start` points to that many initialized bytes that nobody else uses for `'a`.
pub unsafe fn slice_mut<'a>(start: *mut u8, len: usize) -> &'a mut [u8] {
    if len == 0 {
        return &mut [];
    }
    // SAFETY: passed on to the caller.
    unsafe { core::slice::from_raw_parts_mut(start, len) }
}
