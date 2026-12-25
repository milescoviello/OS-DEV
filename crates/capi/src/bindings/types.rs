#[repr(C)]
#[derive(Debug)]
pub struct browser {
    _unused: [u8; 0],
}
pub type browser_t = browser;
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct tcp_conn {
    pub ip: [u8; 4usize],
    pub gw: [u8; 6usize],
    pub sport: u16,
    pub dport: u16,
    pub myseq: u32,
    pub theirseq: u32,
    pub up: core::ffi::c_int,
    pub errno_hint: core::ffi::c_int,
    pub ooo_idx: core::ffi::c_int,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct rtc_time {
    pub year: core::ffi::c_int,
    pub month: core::ffi::c_int,
    pub day: core::ffi::c_int,
    pub hour: core::ffi::c_int,
    pub min: core::ffi::c_int,
    pub sec: core::ffi::c_int,
}
pub type tar_emit_fn = ::core::option::Option<
    unsafe extern "C" fn(
        ctx: *mut core::ffi::c_void,
        name: *const core::ffi::c_char,
        namelen: core::ffi::c_int,
        data: *const u8,
        datalen: core::ffi::c_int,
    ),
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
pub type zip_emit_fn = ::core::option::Option<
    unsafe extern "C" fn(
        ctx: *mut core::ffi::c_void,
        name: *const core::ffi::c_char,
        namelen: core::ffi::c_int,
        data: *const u8,
        datalen: core::ffi::c_int,
    ),
>;
