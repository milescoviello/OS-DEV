mod types;
pub use types::*;

unsafe extern "C" {
    pub fn inflate(
        src: *const u8, srclen: core::ffi::c_int, dst: *mut u8, dstcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn random_bytes(buf: *mut core::ffi::c_void, len: usize) -> core::ffi::c_int;
    pub fn beep(hz: u32, ms: u32);
    pub fn swap_out(phys: u64) -> core::ffi::c_int;
    pub fn task_block();
    pub fn timer_ms() -> u64;
    pub fn vfs_stat(path: *const core::ffi::c_char, st: *mut statx) -> core::ffi::c_int;
}
