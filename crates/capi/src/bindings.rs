mod types;
pub use types::*;

unsafe extern "C" {
    pub fn inflate(
        src: *const u8, srclen: core::ffi::c_int, dst: *mut u8, dstcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn raw_deflate(
        src: *const u8, len: core::ffi::c_int, out: *mut u8, outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn gz_inflate(gz: *const u8, len: core::ffi::c_int, dst: *mut u8, dstcap: core::ffi::c_int)
    -> core::ffi::c_int;
    pub fn gz_deflate(
        src: *const u8, len: core::ffi::c_int, out: *mut u8, outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn tar_extract(
        tar: *const u8, len: core::ffi::c_int, emit: tar_emit_fn, ctx: *mut core::ffi::c_void,
    ) -> core::ffi::c_int;
    pub fn zip_extract(
        zip: *const u8, ziplen: core::ffi::c_int, emit: zip_emit_fn, ctx: *mut core::ffi::c_void, scratch: *mut u8,
        scratchcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
}
