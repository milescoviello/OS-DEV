use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_long, c_void};

use codec::deflate::Matcher;
use codec::{gzip, tar, wav, zip};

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
    unsafe fn wav_parse(
        data: *const u8, len: c_int, channels: *mut c_int, rate: *mut c_int, bits: *mut c_int, pcm_off: *mut c_long,
        pcm_len: *mut c_long,
    ) -> c_int {
        let Some(sound) = wav::parse(slice(data, len.max(0) as usize)) else { return -1 };
        *channels = c_int::from(sound.channels);
        *rate = sound.rate.cast_signed();
        *bits = 16;
        *pcm_off = sound.samples.start as c_long;
        *pcm_len = sound.samples.len() as c_long;
        0
    }
    unsafe fn tar_extract(tar: *const u8, len: c_int, emit: Emit, ctx: *mut c_void) -> c_int {
        let Some(emit) = emit else { return -1 };
        length(tar::extract(slice(tar, len.max(0) as usize), |name, data| {
            emit(ctx, name.as_ptr().cast(), name.len() as c_int, data.as_ptr(), data.len() as c_int)
        }))
    }
}

pub fn with_matcher(compress: impl FnOnce(&mut Matcher) -> Option<usize>) -> c_int {
    let mut matcher = Vec::new();
    if matcher.try_reserve_exact(1).is_err() {
        return -1;
    }
    matcher.push(Matcher::new());
    length(compress(&mut matcher[0]))
}

#[cfg(feature = "deflate")]
export! {
    unsafe fn raw_deflate(src: *const u8, len: c_int, out: *mut u8, outcap: c_int) -> c_int {
        let (data, out) = (slice(src, len.max(0) as usize), zeroed(out, outcap.max(0) as usize));
        with_matcher(|matcher| codec::deflate::deflate(matcher, data, out))
    }
    unsafe fn gz_deflate(src: *const u8, len: c_int, out: *mut u8, outcap: c_int) -> c_int {
        let (data, out) = (slice(src, len.max(0) as usize), zeroed(out, outcap.max(0) as usize));
        with_matcher(|matcher| gzip::compress(matcher, data, out))
    }
}
