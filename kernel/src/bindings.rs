unsafe extern "C" {
    pub fn console_write_n(s: *const core::ffi::c_char, n: core::ffi::c_ulong);
    pub fn console_panic_mode();
    pub fn speaker_tone(hz: u32);
    pub fn speaker_off();
    pub fn beep(hz: u32, ms: u32);
    pub fn speaker_chime();
    pub fn timer_wait(ticks: u64);
}
