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
pub const EPOLL_CTL_ADD: u32 = 1;
pub const EPOLL_CTL_DEL: u32 = 2;
pub const EPOLL_CTL_MOD: u32 = 3;
pub const O_CLOEXEC: u32 = 16;
pub const F_DUPFD: u32 = 0;
pub const F_GETFD: u32 = 1;
pub const F_SETFD: u32 = 2;
pub const F_DUPFD_CLOEXEC: u32 = 1030;
pub const O_WRONLY: u32 = 1;
pub const O_APPEND: u32 = 2;
pub const O_TRUNC: u32 = 4;
pub const O_CREAT: u32 = 8;
pub const ISIG: u32 = 1;
pub const ICANON: u32 = 2;
pub const ECHO: u32 = 8;
pub const RLIMIT_CPU: u32 = 0;
pub const RLIMIT_FSIZE: u32 = 1;
pub const RLIMIT_DATA: u32 = 2;
pub const RLIMIT_CORE: u32 = 4;
pub const RLIMIT_NOFILE: u32 = 7;
pub const RLIMIT_MEMLOCK: u32 = 8;
pub const RLIMIT_NPROC: u32 = 6;
pub const RLIMIT_AS: u32 = 9;
#[repr(C)]
#[derive(Debug)]
pub struct app {
    _unused: [u8; 0],
}
pub type app_t = app;
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct ext2_extent_t {
    pub logical: u64,
    pub physical: u64,
    pub length: u64,
}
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
pub struct siginfo {
    pub si_signo: core::ffi::c_int,
    pub si_errno: core::ffi::c_int,
    pub si_code: core::ffi::c_int,
    pub si_pid: core::ffi::c_int,
    pub si_uid: core::ffi::c_int,
    pub si_status: core::ffi::c_int,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct epoll_event {
    pub events: core::ffi::c_uint,
    pub data: core::ffi::c_ulong,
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
pub struct vfs_dirent {
    pub name: [core::ffi::c_char; 256usize],
    pub size: u32,
    pub date: u16,
    pub time: u16,
}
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
