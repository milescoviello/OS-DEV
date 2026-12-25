#[repr(C)]
#[derive(Debug)]
pub struct app {
    _unused: [u8; 0],
}
pub type app_t = app;
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct blockdev_t {
    pub name: *const core::ffi::c_char,
    pub read: ::core::option::Option<
        unsafe extern "C" fn(
            ctx: *mut core::ffi::c_void,
            lba: u64,
            count: u32,
            buf: *mut core::ffi::c_void,
        ) -> core::ffi::c_int,
    >,
    pub write: ::core::option::Option<
        unsafe extern "C" fn(
            ctx: *mut core::ffi::c_void,
            lba: u64,
            count: u32,
            buf: *const core::ffi::c_void,
        ) -> core::ffi::c_int,
    >,
    pub sectors: u64,
    pub ctx: *mut core::ffi::c_void,
    pub rd_ios: u64,
    pub rd_sectors: u64,
    pub wr_ios: u64,
    pub wr_sectors: u64,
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
unsafe extern "C" {
    pub fn acpi_init();
    pub fn acpi_s5_values() -> core::ffi::c_int;
    pub fn acpi_poweroff();
    pub fn acpi_reboot();
    pub fn aml_count(type_: core::ffi::c_int) -> core::ffi::c_int;
    pub fn aml_has(seg4: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn aml_obj(i: core::ffi::c_int, name_out: *mut core::ffi::c_char) -> core::ffi::c_int;
    pub fn aml_eval_s5() -> core::ffi::c_long;
    pub fn aes128_ctr(data: *mut u8, len: usize, key: *const u8, nonce: *const u8);
    pub fn app_fault_signal(r: *mut registers, cr2: u64) -> core::ffi::c_int;
    pub fn app_title(a: *mut app_t) -> *const core::ffi::c_char;
    pub fn app_sys_getpid() -> core::ffi::c_int;
    pub fn app_scm_drop_conn(ci: core::ffi::c_int);
    pub fn app_shm_open(name: *const core::ffi::c_char, size: u64) -> u64;
    pub fn app_fault_handle(cr2: u64, err: u64) -> core::ffi::c_int;
    pub fn app_singlestep_trap(r: *mut registers);
    pub fn app_signal_deliver(r: *mut registers, signo: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_timer_tick();
    pub fn app_killpg(pgid: core::ffi::c_int, signo: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_fd_read(fd: core::ffi::c_int, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong)
    -> core::ffi::c_long;
    pub fn app_fd_write(
        fd: core::ffi::c_int,
        buf: *const core::ffi::c_void,
        len: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn app_current_pid() -> core::ffi::c_int;
    pub fn app_describe_fault_addr(cr2: u64);
    pub fn app_describe_addr(addr: u64);
    pub fn app_deliver_pending(r: *mut registers) -> core::ffi::c_int;
    pub fn app_alarm_tick();
    pub fn app_cpulimit_tick();
    pub fn app_fault_current(r: *mut registers);
    pub fn app_current() -> *mut app_t;
    pub fn app_is_pledged(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_promises(a: *mut app_t) -> u32;
    pub fn app_unveil_ok(
        a: *mut app_t,
        path: *const core::ffi::c_char,
        need_write: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn audio_pump();
    pub fn blockdev_count() -> core::ffi::c_int;
    pub fn blockdev_get(i: core::ffi::c_int) -> *mut blockdev_t;
    pub fn blockdev_read(i: core::ffi::c_int, lba: u64, count: u32, buf: *mut core::ffi::c_void) -> core::ffi::c_int;
    pub fn blockdev_write(i: core::ffi::c_int, lba: u64, count: u32, buf: *const core::ffi::c_void)
    -> core::ffi::c_int;
    pub fn bpf_load(prog: *const core::ffi::c_void, bytes: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn bpf_loaded() -> core::ffi::c_int;
    pub fn bpf_run(ctx: *const bpf_ctx) -> core::ffi::c_long;
    pub fn bpf_run_prog(prog: *const bpf_insn, n: core::ffi::c_int, ctx: *const bpf_ctx) -> core::ffi::c_long;
    pub fn bpf_verify(in_: *const bpf_insn, n: core::ffi::c_int) -> core::ffi::c_int;
    pub fn bpf_jit_selftest();
    pub fn bpf_format(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn bpf_trace_load(prog: *const core::ffi::c_void, bytes: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn bpf_trace_loaded() -> core::ffi::c_int;
    pub fn bpf_trace_run(ctx: *const bpf_ctx) -> core::ffi::c_long;
    pub fn bpf_map_get(idx: core::ffi::c_uint) -> u64;
    pub fn cas_store(data: *const core::ffi::c_void, len: u32, out_hash: *mut u8) -> core::ffi::c_int;
    pub fn cas_fetch(hash: *const u8, out: *mut core::ffi::c_void, max: u32) -> core::ffi::c_long;
    pub fn cas_format(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn console_init();
    pub fn console_write(s: *const core::ffi::c_char);
    pub fn console_write_n(s: *const core::ffi::c_char, n: core::ffi::c_ulong);
    pub fn console_enable_gfx();
    pub fn console_gfx_release();
    pub fn kprintf(fmt: *const core::ffi::c_char, ...);
    pub fn klog_copy(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn klog_write(buf: *const core::ffi::c_char, n: core::ffi::c_int);
    pub fn console_capture_begin(buf: *mut core::ffi::c_char, max: core::ffi::c_int);
    pub fn console_capture_end() -> core::ffi::c_int;
    pub fn console_selftest();
    pub fn console_in_panic() -> core::ffi::c_int;
    pub fn console_panic_selftest();
    pub fn timer_read(
        ms: *const core::ffi::c_char,
        buf: *mut core::ffi::c_void,
        max: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn eventfd_write(
        name: *const core::ffi::c_char,
        data: *const core::ffi::c_void,
        len: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn eventfd_read(
        name: *const core::ffi::c_char,
        buf: *mut core::ffi::c_void,
        max: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn eventfd_format(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn eventfd_ready(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn fanfs_read(
        name: *const core::ffi::c_char,
        buf: *mut core::ffi::c_void,
        max: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn fanfs_serve() -> core::ffi::c_long;
    pub fn fanfs_wait(namebuf: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_long;
    pub fn fanfs_provide(content: *const core::ffi::c_void, len: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn fb_width() -> core::ffi::c_int;
    pub fn fb_height() -> core::ffi::c_int;
    pub fn fb_pixel(x: core::ffi::c_int, y: core::ffi::c_int, color: u32);
    pub fn fbcon_putc(c: core::ffi::c_char);
    pub fn fifo_make(path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn fifo_pipe(path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn flock_op(path: *const core::ffi::c_char, pid: core::ffi::c_int, op: core::ffi::c_int) -> core::ffi::c_int;
    pub fn flock_release_pid(pid: core::ffi::c_int);
    pub fn flock_format(b: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn rlock_set(
        path: *const core::ffi::c_char,
        pid: core::ffi::c_int,
        type_: core::ffi::c_int,
        start: core::ffi::c_long,
        len: core::ffi::c_long,
        can_block: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn rlock_get(
        path: *const core::ffi::c_char,
        pid: core::ffi::c_int,
        type_: core::ffi::c_int,
        start: core::ffi::c_long,
        len: core::ffi::c_long,
        out_pid: *mut core::ffi::c_int,
        out_type: *mut core::ffi::c_int,
        out_start: *mut core::ffi::c_long,
        out_len: *mut core::ffi::c_long,
    ) -> core::ffi::c_int;
    pub fn fpu_init();
    pub fn fpu_xcr0() -> u64;
    pub fn fsevents_record(op: core::ffi::c_char, path: *const core::ffi::c_char);
    pub fn fsevents_format(buf: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn gdbstub_arm();
    pub fn gdbstub_armed() -> core::ffi::c_int;
    pub fn gdt_init();
    pub fn hpet_init();
    pub fn hpet_present() -> core::ffi::c_int;
    pub fn hpet_hz() -> u64;
    pub fn hpet_counter() -> u64;
    pub fn hpet_ns() -> u64;
    pub fn inflate(
        src: *const u8,
        srclen: core::ffi::c_int,
        dst: *mut u8,
        dstcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn gz_deflate(
        src: *const u8,
        len: core::ffi::c_int,
        out: *mut u8,
        outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn inotify_new() -> core::ffi::c_int;
    pub fn inotify_add(idx: core::ffi::c_int, path: *const core::ffi::c_char, mask: u32) -> core::ffi::c_int;
    pub fn inotify_rm(idx: core::ffi::c_int, wd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn inotify_ref(idx: core::ffi::c_int);
    pub fn inotify_free(idx: core::ffi::c_int);
    pub fn inotify_ready(idx: core::ffi::c_int) -> core::ffi::c_int;
    pub fn inotify_nread(idx: core::ffi::c_int) -> core::ffi::c_long;
    pub fn inotify_read(
        idx: core::ffi::c_int,
        buf: *mut core::ffi::c_void,
        max: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn inotify_feed(op: core::ffi::c_char, path: *const core::ffi::c_char);
    pub fn interrupts_init();
    pub fn interrupts_enable();
    pub fn interrupts_disable();
    pub fn irq_count(line: core::ffi::c_int) -> u64;
    pub fn irq_install_handler(line: u8, handler: irq_handler_fn);
    pub fn irq_route_ioapic(line: u8);
    pub fn irq_route_ioapic_pci(line: u8);
    pub fn irq_is_ioapic_routed(line: u8) -> core::ffi::c_int;
    pub fn watchdog_enable(seconds: core::ffi::c_uint);
    pub fn ioapic_init();
    pub fn ioapic_present() -> core::ffi::c_int;
    pub fn io_uring_enter(ring_uptr: u64) -> core::ffi::c_long;
    pub fn keyboard_init();
    pub fn input_push(c: core::ffi::c_char);
    pub fn input_trygetchar() -> core::ffi::c_int;
    pub fn input_push_raw(ev: core::ffi::c_ushort);
    pub fn input_pop_raw() -> core::ffi::c_int;
    pub fn kheap_init();
    pub fn kmalloc(size: usize) -> *mut core::ffi::c_void;
    pub fn kzalloc(size: usize) -> *mut core::ffi::c_void;
    pub fn kfree(ptr: *mut core::ffi::c_void);
    pub fn kheap_kasan_stats(overflows: *mut u64, checks: *mut u64);
    pub static ksyms: [ksym; 0usize];
    pub static ksyms_count: core::ffi::c_int;
    pub fn ksym_lookup(addr: core::ffi::c_ulong, off_out: *mut core::ffi::c_ulong) -> *const core::ffi::c_char;
    pub fn backtrace(rip: core::ffi::c_ulong, rbp: core::ffi::c_ulong);
    pub fn linux_abi_init_this_cpu();
    pub fn linux_abi_set_kernel_rsp(cpu: core::ffi::c_int, rsp: u64);
    pub fn lx_trace_dump_fault();
    pub fn lx_trace_dump_addr(why: *const core::ffi::c_char, addr: core::ffi::c_ulong);
    pub fn lx_user_backtrace(r: *mut registers);
    pub fn lx_syscalls_made() -> core::ffi::c_ulong;
    pub fn mbox_write(
        name: *const core::ffi::c_char,
        data: *const core::ffi::c_void,
        len: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn mbox_read(
        name: *const core::ffi::c_char,
        buf: *mut core::ffi::c_void,
        max: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn mbox_format(buf: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn mbox_ready(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn measure_init();
    pub fn measure_extend(
        pcr: core::ffi::c_int,
        data: *const core::ffi::c_void,
        len: u64,
        name: *const core::ffi::c_char,
    );
    pub fn measure_format(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn module_load_named(
        image: *const core::ffi::c_void,
        len: core::ffi::c_ulong,
        name: *const core::ffi::c_char,
    ) -> core::ffi::c_long;
    pub fn module_load_builtin() -> core::ffi::c_long;
    pub fn module_selftest();
    pub fn module_unload(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn module_list(buf: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn mouse_init();
    pub fn mouse_x() -> core::ffi::c_int;
    pub fn mouse_y() -> core::ffi::c_int;
    pub fn mouse_buttons() -> core::ffi::c_int;
    pub fn mouse_read_rel(dx: *mut core::ffi::c_int, dy: *mut core::ffi::c_int);
    pub fn mouse_read_wheel() -> core::ffi::c_int;
    pub fn mouse_add_wheel(dz: core::ffi::c_int);
    pub fn mouse_set_abs(x: core::ffi::c_int, y: core::ffi::c_int, buttons: core::ffi::c_int);
    pub fn mouse_paint_at(x: core::ffi::c_int, y: core::ffi::c_int);
    pub fn mouse_cursor_w() -> core::ffi::c_int;
    pub fn mouse_cursor_h() -> core::ffi::c_int;
    pub fn mqueue_open(
        name: *const core::ffi::c_char,
        maxmsg: core::ffi::c_int,
        msgsize: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn mqueue_send(
        idx: core::ffi::c_int,
        buf: *const core::ffi::c_void,
        len: core::ffi::c_ulong,
        prio: core::ffi::c_uint,
    ) -> core::ffi::c_long;
    pub fn mqueue_receive(
        idx: core::ffi::c_int,
        buf: *mut core::ffi::c_void,
        max: core::ffi::c_ulong,
        prio_out: *mut core::ffi::c_uint,
    ) -> core::ffi::c_long;
    pub fn mqueue_format(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn mqueue_getattr(
        idx: core::ffi::c_int,
        flags: *mut core::ffi::c_long,
        maxmsg: *mut core::ffi::c_long,
        msgsize: *mut core::ffi::c_long,
        curmsgs: *mut core::ffi::c_long,
    ) -> core::ffi::c_int;
    pub fn mqueue_setattr(
        idx: core::ffi::c_int,
        new_flags: core::ffi::c_long,
        old_flags_out: *mut core::ffi::c_long,
    ) -> core::ffi::c_int;
    pub fn mqueue_unlink(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn net_ping_gateway() -> core::ffi::c_int;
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
    pub fn notify_signal(
        name: *const core::ffi::c_char,
        data: *const core::ffi::c_void,
        len: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn notify_wait(
        name: *const core::ffi::c_char,
        buf: *mut core::ffi::c_void,
        max: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn notify_format(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn notify_ready(name: *const core::ffi::c_char) -> core::ffi::c_int;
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
    pub fn pcifs_read(
        sub: *const core::ffi::c_char,
        buf: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn pic_mask(line: u8);
    pub fn pic_unmask(line: u8);
    pub fn pipe_new() -> core::ffi::c_int;
    pub fn pipe_read(idx: core::ffi::c_int, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn pipe_write(
        idx: core::ffi::c_int,
        buf: *const core::ffi::c_void,
        len: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn pipe_readable(idx: core::ffi::c_int) -> core::ffi::c_int;
    pub fn pipe_state(
        idx: core::ffi::c_int,
        r_open: *mut core::ffi::c_int,
        w_open: *mut core::ffi::c_int,
        queued: *mut core::ffi::c_int,
        had_writer: *mut core::ffi::c_int,
    );
    pub fn pipe_write_ex(
        idx: core::ffi::c_int,
        buf: *const core::ffi::c_void,
        len: core::ffi::c_ulong,
        nb: core::ffi::c_int,
    ) -> core::ffi::c_long;
    pub fn pipe_writable(idx: core::ffi::c_int) -> core::ffi::c_int;
    pub fn pipe_splice(in_: core::ffi::c_int, out: core::ffi::c_int, max: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn pipe_tee(in_: core::ffi::c_int, out: core::ffi::c_int, max: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn pipe_open_end(idx: core::ffi::c_int, write_end: core::ffi::c_int);
    pub fn pipe_close_end(idx: core::ffi::c_int, write_end: core::ffi::c_int);
    pub fn pmm_init(multiboot_info_phys: u64);
    pub fn pmm_alloc_frame() -> u64;
    pub fn pmm_free_frame(phys: u64);
    pub fn pmm_alloc_contiguous(n: u64, align: u64) -> u64;
    pub fn pmm_free_contiguous(phys: u64, n: u64);
    pub fn pmm_addref(phys: u64);
    pub fn pmm_refcount(phys: u64) -> core::ffi::c_int;
    pub fn pmm_refcountable(phys: u64) -> core::ffi::c_int;
    pub fn pmm_total_bytes() -> u64;
    pub fn pmm_free_bytes() -> u64;
    pub fn prof_control(cmd: *const core::ffi::c_char);
    pub fn prof_format(buf: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn pty_open() -> core::ffi::c_int;
    pub fn pty_read(id: core::ffi::c_int, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn pty_write(id: core::ffi::c_int, buf: *const core::ffi::c_void, len: core::ffi::c_ulong)
    -> core::ffi::c_long;
    pub fn pty_close(id: core::ffi::c_int) -> core::ffi::c_int;
    pub fn pty_ref(id: core::ffi::c_int) -> core::ffi::c_int;
    pub fn pty_disown(id: core::ffi::c_int);
    pub fn pty_ctl(id: core::ffi::c_int, cmd: core::ffi::c_int, arg: core::ffi::c_int) -> core::ffi::c_int;
    pub fn pty_ready(id: core::ffi::c_int) -> core::ffi::c_int;
    pub fn pty_writable(id: core::ffi::c_int) -> core::ffi::c_int;
    pub fn pty_lost_bytes() -> core::ffi::c_ulong;
    pub fn pty_nread(id: core::ffi::c_int) -> core::ffi::c_long;
    pub fn pty_pts_valid(n: core::ffi::c_int) -> core::ffi::c_int;
    pub fn pty_release_pid(pid: core::ffi::c_int);
    pub fn random_init();
    pub fn random_bytes(buf: *mut core::ffi::c_void, len: usize) -> core::ffi::c_int;
    pub fn rtc_now(t: *mut rtc_time);
    pub fn rtc_set(t: *const rtc_time);
    pub fn rtc_unix() -> u32;
    pub fn rtc_selftest();
    pub fn syscall_dispatch(regs: *mut registers);
    pub fn sem_named_open(
        name: *const core::ffi::c_char,
        oflag: core::ffi::c_int,
        value: core::ffi::c_uint,
    ) -> core::ffi::c_int;
    pub fn sem_named_close(idx: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sem_named_unlink(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn sem_named_wait(idx: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sem_named_trywait(idx: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sem_named_post(idx: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sem_named_getvalue(idx: core::ffi::c_int, out: *mut core::ffi::c_int) -> core::ffi::c_int;
    pub fn serial_enable_rx_irq();
    pub fn shm_get(
        name: *const core::ffi::c_char,
        size: u64,
        frames: *mut *mut u64,
        npages: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn shm_format(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn shm_unlink(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn shm_max_bytes() -> u64;
    pub static mut smp_cpu_count: core::ffi::c_int;
    pub static mut smp_selftest_cores: core::ffi::c_int;
    pub static mut smp_selftest_ok: core::ffi::c_int;
    pub fn smp_init();
    pub fn smp_current_cpu() -> core::ffi::c_int;
    pub fn smp_tlb_shootdown_selftest();
    pub fn smp_thread_spawn(fn_: smp_thread_fn, arg: *mut core::ffi::c_void) -> *mut smp_thread_t;
    pub fn smp_thread_yield();
    pub fn smp_thread_join(t: *mut smp_thread_t);
    pub fn speaker_tone(hz: u32);
    pub fn speaker_off();
    pub fn beep(hz: u32, ms: u32);
    pub fn speaker_chime();
    pub fn strace_record(pid: core::ffi::c_int, name: *const core::ffi::c_char, a: u64, b: u64, c: u64, ret: u64);
    pub fn strace_format(pid: core::ffi::c_int, buf: *mut core::ffi::c_char, max: core::ffi::c_int)
    -> core::ffi::c_int;
    pub fn strcmp(a: *const core::ffi::c_char, b: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn swap_active() -> core::ffi::c_int;
    pub fn swap_out(phys: u64) -> core::ffi::c_int;
    pub fn swap_in(slot: core::ffi::c_int, phys: u64) -> core::ffi::c_int;
    pub fn swap_release(slot: core::ffi::c_int);
    pub fn swap_format(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sysv_semget(key: core::ffi::c_int, nsems: core::ffi::c_int, flags: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sysv_semop(id: core::ffi::c_int, sops: *mut sembuf, nsops: core::ffi::c_uint) -> core::ffi::c_int;
    pub fn sysv_semctl(
        id: core::ffi::c_int,
        semnum: core::ffi::c_int,
        cmd: core::ffi::c_int,
        arg: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn sysv_sem_format(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sysv_msgget(key: core::ffi::c_int, flags: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sysv_msgsnd(
        id: core::ffi::c_int,
        mtype: core::ffi::c_long,
        data: *const core::ffi::c_void,
        len: core::ffi::c_int,
        flags: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn sysv_msgrcv(
        id: core::ffi::c_int,
        mtyp: core::ffi::c_long,
        out: *mut core::ffi::c_void,
        max: core::ffi::c_int,
        mtype_out: *mut core::ffi::c_long,
        flags: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn sysv_msgctl(id: core::ffi::c_int, cmd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sysv_msg_format(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sysv_shmget(key: core::ffi::c_int, size: u64, flags: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sysv_shmat(id: core::ffi::c_int) -> u64;
    pub fn sysv_shmctl(id: core::ffi::c_int, cmd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sysv_shm_format(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sched_init();
    pub fn task_finish_switch();
    pub fn task_create(
        entry: ::core::option::Option<unsafe extern "C" fn()>,
        cr3: u64,
        proc_: *mut core::ffi::c_void,
    ) -> *mut task_t;
    pub fn task_create_stack(
        entry: ::core::option::Option<unsafe extern "C" fn()>,
        cr3: u64,
        proc_: *mut core::ffi::c_void,
        stack_size: core::ffi::c_int,
    ) -> *mut task_t;
    pub fn task_create_stack_suspended(
        entry: ::core::option::Option<unsafe extern "C" fn()>,
        cr3: u64,
        proc_: *mut core::ffi::c_void,
        stack_size: core::ffi::c_int,
    ) -> *mut task_t;
    pub fn schedule();
    pub fn task_yield();
    pub fn task_exit();
    pub fn task_free(t: *mut task_t);
    pub fn task_current_id() -> core::ffi::c_int;
    pub fn task_self() -> *mut task_t;
    pub fn task_is_on_cpu(t: *mut task_t) -> core::ffi::c_int;
    pub fn task_cr3_borrow(cr3: u64) -> u64;
    pub fn task_cr3_return(prev: u64);
    pub fn task_set_fs_base(b: u64);
    pub fn task_copy_tls(dst: *mut task_t, src: *mut task_t);
    pub fn task_fs_base() -> u64;
    pub fn task_set_robust(r: u64);
    pub fn task_robust() -> u64;
    pub fn task_block();
    pub fn task_block_timeout(deadline_ms: u64);
    pub fn task_wake(t: *mut task_t);
    pub fn task_sleep_ms(ms: u64);
    pub fn task_stack_low_water(who: *mut *const core::ffi::c_char, total: *mut u64) -> u64;
    pub fn task_set_name(n: *const core::ffi::c_char);
    pub fn task_name_of(t: *mut task_t) -> *const core::ffi::c_char;
    pub fn task_fs_base_live_value() -> u64;
    pub fn task_fs_base_live(live: *mut u64, cached: *mut u64, core: *mut core::ffi::c_int);
    pub fn task_fs_base_last(tid: *mut core::ffi::c_int, seq: *mut u64, now: *mut u64);
    pub fn task_fs_base_stamp(seq: *mut u64, core: *mut core::ffi::c_int);
    pub fn task_nswitch_of(t: *mut task_t) -> u64;
    pub fn task_kernel_enter();
    pub fn task_kernel_leave();
    pub fn task_copy_fpu(dst: *mut task_t, src: *mut task_t);
    pub fn task_fpu_area_size() -> u32;
    pub fn task_fpu_is_xsave() -> core::ffi::c_int;
    pub fn task_fpu_snapshot() -> *const core::ffi::c_void;
    pub fn task_fpu_install(src: *const core::ffi::c_void, len: u32, fx_only: core::ffi::c_int);
    pub fn task_uframe(t: *mut task_t) -> *mut registers;
    pub fn task_stop(t: *mut task_t);
    pub fn task_report_why_idle(t: *mut task_t);
    pub fn task_off_stack(t: *mut task_t) -> core::ffi::c_int;
    pub fn task_cont(t: *mut task_t);
    pub fn task_count() -> core::ffi::c_int;
    pub fn sched_selftest();
    pub fn fpu_xsave_arm();
    pub fn task_snapshot(out: *mut task_info_t, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn task_idle_ms() -> u64;
    pub fn task_idle_hlt_ms() -> u64;
    pub fn idle_hlt();
    pub fn task_runnable_count() -> core::ffi::c_int;
    pub fn task_ctxt_count() -> u64;
    pub fn task_total_spawned() -> u64;
    pub fn task_percore_times(core: core::ffi::c_int, user_ms: *mut u64, sys_ms: *mut u64, idle_ms: *mut u64);
    pub fn task_blocked_count() -> core::ffi::c_int;
    pub fn task_loadavg(out: *mut u64);
    pub fn task_set_nice(nice: core::ffi::c_int) -> core::ffi::c_int;
    pub fn task_get_nice() -> core::ffi::c_int;
    pub fn task_set_sched(policy: core::ffi::c_int, rt_priority: core::ffi::c_int) -> core::ffi::c_int;
    pub fn task_sched_get_priority_max(policy: core::ffi::c_int) -> core::ffi::c_int;
    pub fn task_sched_get_priority_min(policy: core::ffi::c_int) -> core::ffi::c_int;
    pub fn task_get_sched() -> core::ffi::c_int;
    pub fn task_get_sched_priority() -> core::ffi::c_int;
    pub fn task_sched_rr_get_interval(sec: *mut core::ffi::c_long, nsec: *mut core::ffi::c_long);
    pub fn task_set_affinity(mask: u32) -> core::ffi::c_int;
    pub fn task_get_affinity() -> u32;
    pub fn timer_init();
    pub fn timer_calibrate_tsc();
    pub fn timer_ticks() -> u64;
    pub fn timer_ms() -> u64;
    pub fn timer_ns() -> u64;
    pub fn timer_res_ns() -> u64;
    pub fn timer_cycles_per_ms() -> u64;
    pub fn timer_hz() -> u32;
    pub fn timer_tick_ms() -> u32;
    pub fn timer_wait(ticks: u64);
    pub static mut g_unix_verbose: core::ffi::c_int;
    pub fn unix_listen(path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn unix_connect(path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn unix_accept(lid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_send(ep: core::ffi::c_int, buf: *const core::ffi::c_void, len: core::ffi::c_ulong)
    -> core::ffi::c_long;
    pub fn unix_recv(ep: core::ffi::c_int, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn unix_ref(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_close(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_wait_any(eps: *const core::ffi::c_int, n: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_socketpair(a: *mut core::ffi::c_int, b: *mut core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_peer_readers(
        ep: core::ffi::c_int,
        ntid: *mut core::ffi::c_int,
        lasttid: *mut core::ffi::c_int,
        calls: *mut core::ffi::c_ulong,
    );
    pub fn unix_ep_conn(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_readable(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_writable(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_nread(ep: core::ffi::c_int) -> core::ffi::c_long;
    pub fn unix_txqueued(ep: core::ffi::c_int) -> core::ffi::c_long;
    pub fn unix_txroom(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_peer_reader_waiting(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_peer_pid(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_ring_bytes() -> core::ffi::c_int;
    pub fn unix_send_ex(
        ep: core::ffi::c_int,
        buf: *const core::ffi::c_void,
        len: core::ffi::c_ulong,
        nb: core::ffi::c_int,
    ) -> core::ffi::c_long;
    pub fn unix_pending(lid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_accept_nb(lid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_unlisten(lid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_shutdown(ep: core::ffi::c_int, how: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_format(b: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn vdso_init();
    pub fn vdso_tick(ticks: u64);
    pub fn vdso_map(cr3: u64);
    pub fn vdso_set_realtime(unix_sec: u64);
    pub fn vfs_read(
        name: *const core::ffi::c_char,
        buf: *mut core::ffi::c_void,
        max: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn vfs_write(
        name: *const core::ffi::c_char,
        buf: *const core::ffi::c_void,
        len: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn virtio_console_init() -> core::ffi::c_int;
    pub fn virtio_console_selftest();
    pub fn virtio_rng_init() -> core::ffi::c_int;
    pub fn virtio_rng_selftest();
    pub fn vga_set_color(fg: vga_color, bg: vga_color);
    pub fn vmm_init();
    pub fn vmm_map(virt: u64, phys: u64, flags: u64) -> core::ffi::c_int;
    pub fn vmm_create_address_space() -> u64;
    pub fn vmm_destroy_address_space(cr3: u64);
    pub fn vmm_map_to(pml4_phys: u64, virt: u64, phys: u64, flags: u64) -> core::ffi::c_int;
    pub fn vmm_map_huge(virt: u64, phys: u64, flags: u64) -> core::ffi::c_int;
    pub fn vmm_unmap(virt: u64);
    pub fn vmm_translate(virt: u64) -> u64;
    pub fn vmm_translate_in(cr3: u64, virt: u64) -> u64;
    pub fn vmm_pte_in(cr3: u64, virt: u64) -> u64;
    pub fn vmm_set_pte_in(cr3: u64, virt: u64, pte: u64) -> core::ffi::c_int;
    pub fn vmm_unmap_huge(virt: u64);
    pub fn vmm_pt_phys_in(cr3: u64, virt: u64) -> u64;
    pub fn vmm_fork_cow(child_cr3: u64) -> core::ffi::c_int;
    pub fn vmm_protect(virt: u64, flags: u64) -> core::ffi::c_int;
    pub fn vmm_harden_kernel();
    pub fn kstack_alloc(size: u64) -> *mut core::ffi::c_void;
    pub fn kstack_free(stackbase: *mut core::ffi::c_void, size: u64);
    pub fn kstack_selftest();
    pub fn vmm_hhdm_selftest();
    pub fn vmm_user_ok(ptr: u64, len: u64) -> core::ffi::c_int;
    pub fn vmm_user_str_ok(ptr: u64, max: u64) -> core::ffi::c_int;
    pub fn vmm_wss(cr3: u64, out: *mut vmm_wss_t);
    pub fn vmm_clear_accessed(cr3: u64) -> core::ffi::c_int;
    pub fn vmm_invlpg_one(virt: u64);
    pub fn vmm_pte_raw(virt: u64) -> u64;
    pub fn vmm_set_raw(virt: u64, pte: u64);
    pub fn vmm_tlb_shootdown() -> core::ffi::c_int;
    pub fn vmm_tlb_discharge();
    pub fn vmm_tlb_shootdown_count() -> core::ffi::c_ulong;
    pub fn vmm_tlb_selftest() -> core::ffi::c_int;
    pub fn cpu_harden_ap();
    pub fn app_note_unix_peer_ready(peer_ep: core::ffi::c_int);
}
