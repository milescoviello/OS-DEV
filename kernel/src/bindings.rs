pub type smp_fn = ::core::option::Option<
    unsafe extern "C" fn(lo: core::ffi::c_int, hi: core::ffi::c_int, ctx: *mut core::ffi::c_void),
>;
unsafe extern "C" {
    pub fn aes128_ctr(data: *mut u8, len: usize, key: *const u8, nonce: *const u8);
    pub fn console_write_n(s: *const core::ffi::c_char, n: core::ffi::c_ulong);
    pub fn console_panic_mode();
    pub fn gz_deflate(
        src: *const u8,
        len: core::ffi::c_int,
        out: *mut u8,
        outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn raw_deflate(
        src: *const u8,
        len: core::ffi::c_int,
        out: *mut u8,
        outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn kmalloc(size: usize) -> *mut core::ffi::c_void;
    pub fn kfree(ptr: *mut core::ffi::c_void);
    pub fn smp_parallel_for(n: core::ffi::c_int, fn_: smp_fn, ctx: *mut core::ffi::c_void);
    pub fn speaker_tone(hz: u32);
    pub fn speaker_off();
    pub fn beep(hz: u32, ms: u32);
    pub fn speaker_chime();
    pub fn timer_wait(ticks: u64);
}
