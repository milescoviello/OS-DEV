mod types;
pub use types::*;

unsafe extern "C" {
    pub fn sys_exit(code: core::ffi::c_int);
    pub fn sys_pollkey() -> core::ffi::c_int;
    pub fn sys_sleep(ms: core::ffi::c_int);
    pub fn sys_uptime_ms() -> core::ffi::c_ulong;
    pub fn sys_gfx_init(w: core::ffi::c_int, h: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sys_gfx_blit(pixels: *const core::ffi::c_void) -> core::ffi::c_int;
    pub fn malloc(n: core::ffi::c_ulong) -> *mut core::ffi::c_void;
    pub fn free(p: *mut core::ffi::c_void);
    pub fn print(s: *const core::ffi::c_char);
}
