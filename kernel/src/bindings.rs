#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct pci_device_t {
    pub bus: u8,
    pub slot: u8,
    pub func: u8,
    pub vendor_id: u16,
    pub device_id: u16,
    pub class_id: u8,
    pub subclass: u8,
    pub prog_if: u8,
    pub valid: core::ffi::c_int,
}
pub type smp_fn = ::core::option::Option<
    unsafe extern "C" fn(lo: core::ffi::c_int, hi: core::ffi::c_int, ctx: *mut core::ffi::c_void),
>;
pub const task_state_t_TASK_READY: task_state_t = 0;
pub const task_state_t_TASK_RUNNING: task_state_t = 1;
pub const task_state_t_TASK_BLOCKED: task_state_t = 2;
pub const task_state_t_TASK_DEAD: task_state_t = 3;
pub const task_state_t_TASK_STOPPED: task_state_t = 4;
pub type task_state_t = core::ffi::c_uint;
#[repr(C)]
#[derive(Debug)]
pub struct registers {
    _unused: [u8; 0],
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct task {
    pub rsp: u64,
    pub next: *mut task,
    pub entry: ::core::option::Option<unsafe extern "C" fn()>,
    pub stack_base: u64,
    pub kstack_top: u64,
    pub cr3: u64,
    pub proc_: *mut core::ffi::c_void,
    pub id: core::ffi::c_int,
    pub state: task_state_t,
    pub fxbuf: *mut u8,
    pub name: [core::ffi::c_char; 16usize],
    pub run_ms: u64,
    pub last_in: u64,
    pub nswitch: u64,
    pub in_kernel: core::ffi::c_int,
    pub stop_pending: core::ffi::c_int,
    pub utime_ms: u64,
    pub stime_ms: u64,
    pub nvcsw: u64,
    pub nivcsw: u64,
    pub rq_wait_ms: u64,
    pub ready_since: u64,
    pub wchan: u64,
    pub vruntime: u64,
    pub weight: u32,
    pub nice: core::ffi::c_int,
    pub policy: core::ffi::c_int,
    pub rt_priority: core::ffi::c_int,
    pub rt_ticks: core::ffi::c_int,
    pub wake_at: u64,
    pub off_cpu: core::ffi::c_int,
    pub fault_depth: core::ffi::c_int,
    pub wake_pending: core::ffi::c_int,
    pub uframe: *mut registers,
    pub start_frame: *mut registers,
    pub fs_base: u64,
    pub fs_stamp: u64,
    pub fs_core: core::ffi::c_int,
    pub robust: u64,
    pub clear_child_tid: u64,
    pub sig_pending: u64,
    pub sig_blocked: u64,
    pub sig_saved: *mut core::ffi::c_void,
    pub sig_uctx: u64,
    pub sig_alt_base: u64,
    pub sig_alt_size: u64,
    pub sig_q_value: u64,
    pub sig_q_code: core::ffi::c_int,
    pub sig_in: core::ffi::c_int,
    pub sig_entry_rsp: u64,
    pub pin_core: core::ffi::c_int,
    pub is_floor: core::ffi::c_int,
    pub affinity: u32,
    pub lx_fault_addr: u64,
    pub lx_fault_err: u64,
    pub lx_fault_trapno: u64,
    pub lx_fault_cr2: u64,
    pub lx_fault_code: core::ffi::c_int,
    pub lx_fault_signo: core::ffi::c_int,
    pub lx_fault_valid: core::ffi::c_int,
    pub lx_frame_mask: u64,
    pub lx_frame_mask_set: core::ffi::c_int,
}
pub type task_t = task;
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
    pub fn cookie_header_for(
        host: *const core::ffi::c_char,
        path: *const core::ffi::c_char,
        secure: core::ffi::c_int,
        out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn cookie_script_view(
        host: *const core::ffi::c_char,
        path: *const core::ffi::c_char,
        secure: core::ffi::c_int,
        out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn cookie_harvest_from(
        host: *const core::ffi::c_char,
        path: *const core::ffi::c_char,
        resp: *const core::ffi::c_char,
        len: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn cookie_set_one(
        host: *const core::ffi::c_char,
        path: *const core::ffi::c_char,
        hdr: *const core::ffi::c_char,
    ) -> core::ffi::c_int;
    pub fn cookie_reset();
    pub fn pci_read32(bus: u8, slot: u8, func: u8, off: u8) -> u32;
    pub fn pci_write32(bus: u8, slot: u8, func: u8, off: u8, v: u32);
    pub fn pci_read8(bus: u8, slot: u8, func: u8, off: u8) -> u8;
    pub fn pci_read16(bus: u8, slot: u8, func: u8, off: u8) -> u16;
    pub fn pci_write8(bus: u8, slot: u8, func: u8, off: u8, v: u8);
    pub fn pci_write16(bus: u8, slot: u8, func: u8, off: u8, v: u16);
    pub fn pci_find_cap(d: *const pci_device_t, cap_id: u8) -> u8;
    pub fn pci_find(vendor: u16, device: u16) -> pci_device_t;
    pub fn pci_find_class(class_id: u8, subclass: u8, prog_if: u8) -> pci_device_t;
    pub fn pci_bar(d: *const pci_device_t, bar: core::ffi::c_int) -> u32;
    pub fn pci_irq_line(d: *const pci_device_t) -> u8;
    pub fn pci_enable_bus_master(d: *const pci_device_t);
    pub fn pci_enumerate();
    pub fn pci_collect(out: *mut pci_device_t, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn pci_selftest();
    pub fn smp_parallel_for(n: core::ffi::c_int, fn_: smp_fn, ctx: *mut core::ffi::c_void);
    pub fn speaker_tone(hz: u32);
    pub fn speaker_off();
    pub fn beep(hz: u32, ms: u32);
    pub fn speaker_chime();
    pub fn task_create_stack(
        entry: ::core::option::Option<unsafe extern "C" fn()>,
        cr3: u64,
        proc_: *mut core::ffi::c_void,
        stack_size: core::ffi::c_int,
    ) -> *mut task_t;
    pub fn task_yield();
    pub fn task_exit();
    pub fn timer_ticks() -> u64;
    pub fn timer_wait(ticks: u64);
}
