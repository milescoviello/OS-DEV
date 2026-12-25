pub const APP_FD_EAGAIN: i32 = -11;
pub const MAX_APPS: u32 = 32;
pub const USER_CS: u32 = 27;
pub const USER_DS: u32 = 35;
pub const TCIFLUSH: u32 = 0;
pub const TCOFLUSH: u32 = 1;
pub const TCIOFLUSH: u32 = 2;
pub const SOL_SOCKET: u32 = 1;
pub const SO_REUSEADDR: u32 = 2;
pub const SO_KEEPALIVE: u32 = 9;
pub const SO_ERROR: u32 = 4;
pub const SO_RCVTIMEO: u32 = 20;
pub const IPPROTO_TCP: u32 = 6;
pub const TCP_NODELAY: u32 = 1;
pub const ENETUNREACH: u32 = 101;
pub const ENOBUFS: u32 = 105;
pub const ETIMEDOUT: u32 = 110;
pub const ECONNREFUSED: u32 = 111;
pub const ISIG: u32 = 1;
pub const ICANON: u32 = 2;
pub const ECHO: u32 = 8;
pub type app_t = app;
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct bpf_insn {
    pub op: u8,
    pub a: u8,
    pub b: u8,
    pub _pad: u8,
    pub imm: i32,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct bpf_ctx {
    pub dir: u32,
    pub proto: u32,
    pub sport: u32,
    pub dport: u32,
    pub len: u32,
}
#[repr(C)]
#[derive(Debug)]
pub struct registers {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rbp: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rbx: u64,
    pub rax: u64,
    pub int_no: u64,
    pub err_code: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}
pub type irq_handler_fn = ::core::option::Option<unsafe extern "C" fn(regs: *mut registers)>;
pub const task_state_t_TASK_READY: task_state_t = 0;
pub const task_state_t_TASK_RUNNING: task_state_t = 1;
pub const task_state_t_TASK_BLOCKED: task_state_t = 2;
pub const task_state_t_TASK_DEAD: task_state_t = 3;
pub const task_state_t_TASK_STOPPED: task_state_t = 4;
pub type task_state_t = core::ffi::c_uint;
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
    pub locks: core::ffi::c_int,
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
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct task_info_t {
    pub id: core::ffi::c_int,
    pub state: core::ffi::c_int,
    pub proc_: *mut core::ffi::c_void,
    pub run_ms: u64,
    pub nswitch: u64,
    pub rq_wait_ms: u64,
    pub wchan: u64,
    pub nice: core::ffi::c_int,
    pub policy: core::ffi::c_int,
    pub rt_priority: core::ffi::c_int,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct ext2_extent_t {
    pub logical: u64,
    pub physical: u64,
    pub length: u64,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct vfs_dirent {
    pub name: [core::ffi::c_char; 256usize],
    pub size: u32,
    pub date: u16,
    pub time: u16,
}
#[repr(C)]
#[derive(Debug)]
pub struct app {
    pub used: core::ffi::c_int,
    pub pid: core::ffi::c_int,
    pub task: *mut task_t,
    pub thr: [*mut task_t; 192usize],
    pub title: *const core::ffi::c_char,
    pub titlebuf: [core::ffi::c_char; 24usize],
    pub exe_path: [core::ffi::c_char; 256usize],
    pub cr3: u64,
    pub entry: u64,
    pub ustack: u64,
    pub heap_end: u64,
    pub vma: [app__bindgen_ty_1; 4096usize],
    pub nvma: core::ffi::c_int,
    pub vma_lk: core::ffi::c_int,
    pub out_to: *mut app,
    pub cr3_borrowed: core::ffi::c_int,
    pub vfork_parent: core::ffi::c_int,
    pub vfork_waiting: core::ffi::c_int,
    pub lxcalls: core::ffi::c_ulong,
    pub lxcalls_seen: core::ffi::c_ulong,
    pub stall_ticks: core::ffi::c_int,
    pub stall_told: core::ffi::c_int,
    pub vma_owner: *mut core::ffi::c_void,
    pub vma_depth: core::ffi::c_int,
    pub mmap_next: u64,
    pub mlock_future: core::ffi::c_int,
    pub aslr_mmap_base: u64,
    pub minflt: u64,
    pub majflt: u64,
    pub cwd_synth: core::ffi::c_int,
    pub cwd_sub: [core::ffi::c_char; 128usize],
    pub cwd_fat: u32,
    pub last_fault_page: u64,
    pub last_fault_err: u64,
    pub fault_repeat: core::ffi::c_int,
    pub cwd_path: [core::ffi::c_char; 160usize],
    pub fork_sig_blocked: u64,
    pub lxabi: core::ffi::c_int,
    pub unmapped_told: core::ffi::c_int,
    pub traced: core::ffi::c_int,
    pub gfx: *mut u32,
    pub gfx_w: core::ffi::c_int,
    pub gfx_h: core::ffi::c_int,
    pub rawkb: core::ffi::c_int,
    pub rawiq: [core::ffi::c_ushort; 64usize],
    pub rqh: core::ffi::c_int,
    pub rqt: core::ffi::c_int,
    pub ms_x: core::ffi::c_int,
    pub ms_y: core::ffi::c_int,
    pub ms_btn: core::ffi::c_int,
    pub ms_dx: core::ffi::c_int,
    pub ms_dy: core::ffi::c_int,
    pub exited: core::ffi::c_int,
    pub kill: core::ffi::c_int,
    pub oom_adj: core::ffi::c_int,
    pub gdirty: core::ffi::c_int,
    pub launch_arg: [core::ffi::c_char; 128usize],
    pub promises: u32,
    pub pledged: core::ffi::c_int,
    pub uv: [app__bindgen_ty_2; 8usize],
    pub nuv: core::ffi::c_int,
    pub reaping: core::ffi::c_int,
    pub syshist: [core::ffi::c_uint; 460usize],
    pub syshist_seen: [core::ffi::c_uint; 460usize],
    pub uv_active: core::ffi::c_int,
    pub uv_locked: core::ffi::c_int,
    pub exec_img: *const core::ffi::c_void,
    pub exec_imgsz: u64,
    pub exec_argv: *const *const core::ffi::c_char,
    pub exec_envp: *const *const core::ffi::c_char,
    pub fork_frame: registers,
    pub parent: core::ffi::c_int,
    pub pgid: core::ffi::c_int,
    pub sid: core::ffi::c_int,
    pub rchar: u64,
    pub wchar: u64,
    pub rlim_nproc: u64,
    pub rlim_as: u64,
    pub rlim_data: u64,
    pub rlim_nofile: u64,
    pub rlim_cpu: u64,
    pub cpulimit_next: u64,
    pub rlim_fsize: u64,
    pub rlim_memlock: u64,
    pub rlim_core: u64,
    pub pdeathsig: core::ffi::c_int,
    pub exit_code: core::ffi::c_int,
    pub kill_sig: core::ffi::c_int,
    pub zombie: core::ffi::c_int,
    pub waiting: core::ffi::c_int,
    pub ns_id: core::ffi::c_int,
    pub sstep_rips: [u64; 64usize],
    pub sstep_n: core::ffi::c_int,
    pub sstep_remaining: core::ffi::c_int,
    pub sc_mask: [u64; 2usize],
    pub sc_armed: core::ffi::c_int,
    pub sc_pending: core::ffi::c_int,
    pub sc_nr: u64,
    pub sc_a: u64,
    pub sc_b: u64,
    pub sc_c: u64,
    pub sc_retval: core::ffi::c_long,
    pub sc_run_real: core::ffi::c_int,
    pub sc_sup: *mut core::ffi::c_void,
    pub ptraced: core::ffi::c_int,
    pub trace_stopped: core::ffi::c_int,
    pub trace_sig: core::ffi::c_int,
    pub trace_sup: *mut core::ffi::c_void,
    pub trace_stepping: core::ffi::c_int,
    pub cowq: [u64; 64usize],
    pub ncowq: core::ffi::c_int,
    pub fd: [app_fdent; 1024usize],
    pub seccomp_prog: [bpf_insn; 64usize],
    pub seccomp_n: core::ffi::c_int,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct app__bindgen_ty_1 {
    pub start: u64,
    pub len: u64,
    pub sealed: core::ffi::c_int,
    pub uffd: core::ffi::c_int,
    pub file_backed: core::ffi::c_int,
    pub locked: core::ffi::c_int,
    pub huge: core::ffi::c_int,
    pub shared: core::ffi::c_int,
    pub foff: u64,
    pub fidx: core::ffi::c_short,
    pub mfd: core::ffi::c_short,
    pub prot: u8,
    pub fvalid: u64,
    pub oline: core::ffi::c_ushort,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct app__bindgen_ty_2 {
    pub path: [core::ffi::c_char; 48usize],
    pub perms: u8,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct app_fdent {
    pub used: u8,
    pub type_: u8,
    pub write_end: u8,
    pub obj: core::ffi::c_int,
    pub path: [core::ffi::c_char; 256usize],
    pub off: core::ffi::c_long,
    pub cloexec: u8,
    pub nonblock: u8,
    pub peer_ip: [u8; 4usize],
    pub peer_port: u16,
    pub epwatch: u8,
    pub sndbuf: core::ffi::c_int,
    pub rcvbuf: core::ffi::c_int,
    pub sockflags: u32,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct io_sqe {
    pub op: u32,
    pub flags: u32,
    pub a: u64,
    pub b: u64,
    pub c: u64,
    pub user_data: u64,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct io_cqe {
    pub user_data: u64,
    pub res: i64,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct io_ring {
    pub sq_head: u32,
    pub sq_tail: u32,
    pub cq_head: u32,
    pub cq_tail: u32,
    pub _resv: [u32; 4usize],
    pub sqe: [io_sqe; 16usize],
    pub cqe: [io_cqe; 16usize],
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct ksym {
    pub addr: core::ffi::c_ulong,
    pub name: *const core::ffi::c_char,
}
#[repr(C, packed)]
#[derive(Debug, Copy, Clone)]
pub struct multiboot_info {
    pub flags: u32,
    pub mem_lower: u32,
    pub mem_upper: u32,
    pub boot_device: u32,
    pub cmdline: u32,
    pub mods_count: u32,
    pub mods_addr: u32,
    pub syms: [u32; 4usize],
    pub mmap_length: u32,
    pub mmap_addr: u32,
    pub drives_length: u32,
    pub drives_addr: u32,
    pub config_table: u32,
    pub boot_loader_name: u32,
    pub apm_table: u32,
    pub vbe_control_info: u32,
    pub vbe_mode_info: u32,
    pub vbe_mode: u16,
    pub vbe_interface_seg: u16,
    pub vbe_interface_off: u16,
    pub vbe_interface_len: u16,
    pub framebuffer_addr: u64,
    pub framebuffer_pitch: u32,
    pub framebuffer_width: u32,
    pub framebuffer_height: u32,
    pub framebuffer_bpp: u8,
    pub framebuffer_type: u8,
}
#[repr(C, packed)]
#[derive(Debug, Copy, Clone)]
pub struct multiboot_mmap_entry {
    pub size: u32,
    pub addr: u64,
    pub len: u64,
    pub type_: u32,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct net_settings_t {
    pub ip: [u8; 4usize],
    pub gateway: [u8; 4usize],
    pub dns: [u8; 4usize],
    pub mac: [u8; 6usize],
    pub is_leased: core::ffi::c_int,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct tcp_conn {
    pub id: u32,
    pub up: core::ffi::c_int,
}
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
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct flock {
    pub l_type: core::ffi::c_short,
    pub l_whence: core::ffi::c_short,
    pub l_start: core::ffi::c_long,
    pub l_len: core::ffi::c_long,
    pub l_pid: core::ffi::c_int,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct termios {
    pub c_lflag: core::ffi::c_uint,
    pub c_cc: [core::ffi::c_uchar; 8usize],
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct statx {
    pub stx_mode: core::ffi::c_uint,
    pub stx_nlink: core::ffi::c_uint,
    pub stx_size: core::ffi::c_ulong,
    pub stx_blocks: core::ffi::c_ulong,
    pub stx_mtime: core::ffi::c_ulong,
    pub stx_ctime: core::ffi::c_ulong,
    pub stx_atime: core::ffi::c_ulong,
    pub stx_ino: core::ffi::c_uint,
    pub stx_blksize: core::ffi::c_uint,
    pub stx_rdev: core::ffi::c_ulong,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct sembuf {
    pub sem_num: core::ffi::c_short,
    pub sem_op: core::ffi::c_short,
    pub sem_flg: core::ffi::c_short,
}
#[repr(C)]
#[derive(Debug)]
pub struct smp_thread {
    _unused: [u8; 0],
}
pub type smp_thread_t = smp_thread;
pub type smp_thread_fn = ::core::option::Option<unsafe extern "C" fn(arg: *mut core::ffi::c_void)>;
pub const vga_color_VGA_BLACK: vga_color = 0;
pub const vga_color_VGA_BLUE: vga_color = 1;
pub const vga_color_VGA_GREEN: vga_color = 2;
pub const vga_color_VGA_CYAN: vga_color = 3;
pub const vga_color_VGA_RED: vga_color = 4;
pub const vga_color_VGA_MAGENTA: vga_color = 5;
pub const vga_color_VGA_BROWN: vga_color = 6;
pub const vga_color_VGA_LIGHT_GREY: vga_color = 7;
pub const vga_color_VGA_DARK_GREY: vga_color = 8;
pub const vga_color_VGA_LIGHT_BLUE: vga_color = 9;
pub const vga_color_VGA_LIGHT_GREEN: vga_color = 10;
pub const vga_color_VGA_LIGHT_CYAN: vga_color = 11;
pub const vga_color_VGA_LIGHT_RED: vga_color = 12;
pub const vga_color_VGA_LIGHT_MAGENTA: vga_color = 13;
pub const vga_color_VGA_YELLOW: vga_color = 14;
pub const vga_color_VGA_WHITE: vga_color = 15;
pub type vga_color = core::ffi::c_uint;
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct vmm_wss_t {
    pub resident: u64,
    pub referenced: u64,
    pub dirty: u64,
    pub writable: u64,
}
