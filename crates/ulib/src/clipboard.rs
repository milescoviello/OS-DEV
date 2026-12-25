use crate::bindings::{SYS_clip_get, SYS_clip_set};
use crate::calls::call;

pub fn paste(out: &mut [u8]) -> &mut [u8] {
    // SAFETY: the kernel writes at most `out.len()` bytes there.
    let len = unsafe { call(SYS_clip_get, [out.as_mut_ptr().addr() as u64, out.len() as u64, 0, 0, 0, 0]) };
    &mut out[..usize::try_from(len).unwrap_or(0)]
}

pub fn copy(text: &[u8]) -> bool {
    // SAFETY: the kernel only reads the text.
    unsafe { call(SYS_clip_set, [text.as_ptr().addr() as u64, text.len() as u64, 0, 0, 0, 0]) >= 0 }
}
