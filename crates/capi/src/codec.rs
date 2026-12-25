use core::ffi::{c_char, c_int, c_void};

use codec::{gzip, tar, zip};

use crate::export;
use crate::memory::{length, slice, zeroed};

type Emit = Option<unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *const u8, c_int)>;

export! {
    unsafe fn inflate(src: *const u8, srclen: c_int, dst: *mut u8, dstcap: c_int) -> c_int {
        length(codec::inflate::inflate(slice(src, srclen.max(0) as usize), zeroed(dst, dstcap.max(0) as usize)))
    }
    unsafe fn gz_inflate(gz: *const u8, len: c_int, dst: *mut u8, dstcap: c_int) -> c_int {
        length(gzip::decompress(slice(gz, len.max(0) as usize), zeroed(dst, dstcap.max(0) as usize)))
    }
    unsafe fn zip_extract(
        zip: *const u8, ziplen: c_int, emit: Emit, ctx: *mut c_void, scratch: *mut u8, scratchcap: c_int,
    ) -> c_int {
        let Some(emit) = emit else { return -1 };
        let (archive, room) = (slice(zip, ziplen.max(0) as usize), zeroed(scratch, scratchcap.max(0) as usize));
        length(zip::extract(archive, room, |name, data| {
            emit(ctx, name.as_ptr().cast(), name.len() as c_int, data.as_ptr(), data.len() as c_int)
        }))
    }
    unsafe fn tar_extract(tar: *const u8, len: c_int, emit: Emit, ctx: *mut c_void) -> c_int {
        let Some(emit) = emit else { return -1 };
        length(tar::extract(slice(tar, len.max(0) as usize), |name, data| {
            emit(ctx, name.as_ptr().cast(), name.len() as c_int, data.as_ptr(), data.len() as c_int)
        }))
    }
}
