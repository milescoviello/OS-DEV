pub const WL_MAXCLIENT: u32 = 8;
pub const USER_CS: u32 = 27;
pub const USER_DS: u32 = 35;
pub const SYS_write: u32 = 1;
pub const SYS_exit: u32 = 2;
pub const SYS_getpid: u32 = 3;
pub const SYS_read: u32 = 4;
pub const SYS_list: u32 = 5;
pub const SYS_readfile: u32 = 6;
pub const SYS_time: u32 = 7;
pub const SYS_beep: u32 = 8;
pub const SYS_sysinfo: u32 = 9;
pub const SYS_clear: u32 = 10;
pub const SYS_reboot: u32 = 11;
pub const SYS_writefile: u32 = 12;
pub const SYS_ping: u32 = 13;
pub const SYS_resolve: u32 = 14;
pub const SYS_delete: u32 = 15;
pub const SYS_spawn: u32 = 16;
pub const SYS_sleep: u32 = 17;
pub const SYS_http: u32 = 18;
pub const SYS_browse: u32 = 19;
pub const SYS_mkdir: u32 = 20;
pub const SYS_chdir: u32 = 21;
pub const SYS_tree: u32 = 22;
pub const SYS_ps: u32 = 23;
pub const SYS_pollkey: u32 = 24;
pub const SYS_df: u32 = 25;
pub const SYS_find: u32 = 26;
pub const SYS_sha256: u32 = 27;
pub const SYS_crypt: u32 = 28;
pub const SYS_history: u32 = 29;
pub const SYS_https: u32 = 30;
pub const SYS_setcolor: u32 = 32;
pub const SYS_pinghost: u32 = 33;
pub const SYS_netinfo: u32 = 34;
pub const SYS_apps: u32 = 35;
pub const SYS_sha512: u32 = 36;
pub const SYS_screenshot: u32 = 37;
pub const SYS_gunzip: u32 = 38;
pub const SYS_gzip: u32 = 39;
pub const SYS_unzip: u32 = 40;
pub const SYS_untar: u32 = 41;
pub const SYS_sbrk: u32 = 42;
pub const SYS_uptime_ms: u32 = 43;
pub const SYS_gfx_init: u32 = 44;
pub const SYS_gfx_blit: u32 = 45;
pub const SYS_setkbmode: u32 = 46;
pub const SYS_getkbevent: u32 = 47;
pub const SYS_pcm: u32 = 48;
pub const SYS_playwav: u32 = 49;
pub const SYS_pcm_stream: u32 = 50;
pub const SYS_pcm_avail: u32 = 51;
pub const SYS_mouse: u32 = 52;
pub const SYS_playbg: u32 = 53;
pub const SYS_audiostop: u32 = 54;
pub const SYS_mouse_rel: u32 = 55;
pub const SYS_caret: u32 = 56;
pub const SYS_clip_get: u32 = 57;
pub const SYS_clip_set: u32 = 58;
pub const SYS_getarg: u32 = 59;
pub const SYS_savebmp: u32 = 60;
pub const SYS_setwall: u32 = 61;
pub const SYS_lspci: u32 = 62;
pub const SYS_lsblk: u32 = 63;
pub const SYS_poweroff: u32 = 64;
pub const SYS_kill: u32 = 65;
pub const SYS_mounts: u32 = 66;
pub const SYS_mmap: u32 = 67;
pub const SYS_munmap: u32 = 68;
pub const SYS_signal: u32 = 69;
pub const SYS_raise: u32 = 70;
pub const SYS_sigreturn: u32 = 71;
pub const SYS_getrandom: u32 = 72;
pub const SYS_pledge: u32 = 73;
pub const SYS_unveil: u32 = 74;
pub const SYS_symlink: u32 = 75;
pub const SYS_jail: u32 = 76;
pub const SYS_ringbuf: u32 = 77;
pub const SYS_mprotect: u32 = 78;
pub const SYS_bind: u32 = 79;
pub const SYS_dhcp: u32 = 80;
pub const SYS_cas_store: u32 = 81;
pub const SYS_cas_fetch: u32 = 82;
pub const SYS_tftp: u32 = 83;
pub const SYS_madvise: u32 = 84;
pub const SYS_alarm: u32 = 85;
pub const SYS_sntp: u32 = 86;
pub const SYS_swapout: u32 = 87;
pub const SYS_losetup: u32 = 88;
pub const SYS_shm_open: u32 = 89;
pub const SYS_futex: u32 = 90;
pub const SYS_fork: u32 = 91;
pub const SYS_waitpid: u32 = 92;
pub const SYS_exec: u32 = 93;
pub const SYS_unshare: u32 = 94;
pub const SYS_singlestep: u32 = 95;
pub const SYS_seccomp: u32 = 96;
pub const SYS_seccomp_wait: u32 = 97;
pub const SYS_seccomp_reply: u32 = 98;
pub const SYS_fswait: u32 = 99;
pub const SYS_signalfd: u32 = 100;
pub const SYS_fanotify_serve: u32 = 101;
pub const SYS_fanotify_wait: u32 = 102;
pub const SYS_fanotify_provide: u32 = 103;
pub const SYS_io_uring_enter: u32 = 104;
pub const SYS_mseal: u32 = 105;
pub const SYS_tcp_serve: u32 = 106;
pub const SYS_uffd_register: u32 = 107;
pub const SYS_uffd_read: u32 = 108;
pub const SYS_uffd_copy: u32 = 109;
pub const SYS_mmap_file: u32 = 110;
pub const SYS_clone: u32 = 111;
pub const SYS_gettid: u32 = 112;
pub const SYS_thread_exit: u32 = 113;
pub const SYS_join: u32 = 114;
pub const SYS_set_tls: u32 = 115;
pub const SYS_set_robust_list: u32 = 116;
pub const SYS_overlay: u32 = 117;
pub const SYS_mincore: u32 = 118;
pub const SYS_mlock: u32 = 119;
pub const SYS_munlock: u32 = 120;
pub const SYS_getrusage: u32 = 121;
pub const SYS_fiemap: u32 = 122;
pub const SYS_fallocate: u32 = 123;
pub const SYS_mq_open: u32 = 124;
pub const SYS_mq_send: u32 = 125;
pub const SYS_mq_receive: u32 = 126;
pub const SYS_mmap_huge: u32 = 127;
pub const SYS_semget: u32 = 128;
pub const SYS_semop: u32 = 129;
pub const SYS_semctl: u32 = 130;
pub const SYS_msgget: u32 = 131;
pub const SYS_msgsnd: u32 = 132;
pub const SYS_msgrcv: u32 = 133;
pub const SYS_shmget: u32 = 134;
pub const SYS_shmat: u32 = 135;
pub const SYS_shmdt: u32 = 136;
pub const SYS_process_vm_read: u32 = 137;
pub const SYS_getrlimit: u32 = 138;
pub const SYS_setrlimit: u32 = 139;
pub const SYS_process_vm_write: u32 = 140;
pub const SYS_unix_listen: u32 = 141;
pub const SYS_unix_connect: u32 = 142;
pub const SYS_unix_accept: u32 = 143;
pub const SYS_unix_send: u32 = 144;
pub const SYS_unix_recv: u32 = 145;
pub const SYS_unix_close: u32 = 146;
pub const SYS_unix_wait_any: u32 = 147;
pub const SYS_nice: u32 = 148;
pub const SYS_sched_setscheduler: u32 = 149;
pub const SYS_statx: u32 = 150;
pub const SYS_tcgetattr: u32 = 151;
pub const SYS_tcsetattr: u32 = 152;
pub const SYS_setpgid: u32 = 153;
pub const SYS_getpgid: u32 = 154;
pub const SYS_setsid: u32 = 155;
pub const SYS_tcsetpgrp: u32 = 156;
pub const SYS_killpg: u32 = 157;
pub const SYS_flock: u32 = 158;
pub const SYS_mremap: u32 = 159;
pub const SYS_copy_file_range: u32 = 160;
pub const SYS_setxattr: u32 = 161;
pub const SYS_getxattr: u32 = 162;
pub const SYS_listxattr: u32 = 163;
pub const SYS_removexattr: u32 = 164;
pub const SYS_pty_open: u32 = 165;
pub const SYS_pty_read: u32 = 166;
pub const SYS_pty_write: u32 = 167;
pub const SYS_pty_close: u32 = 168;
pub const SYS_pty_ctl: u32 = 169;
pub const SYS_pipe: u32 = 170;
pub const SYS_fdread: u32 = 171;
pub const SYS_fdwrite: u32 = 172;
pub const SYS_fdclose: u32 = 173;
pub const SYS_dup2: u32 = 174;
pub const SYS_mkfifo: u32 = 175;
pub const SYS_fifo_open: u32 = 176;
pub const SYS_seccomp_filter: u32 = 177;
pub const SYS_open: u32 = 178;
pub const SYS_lseek: u32 = 179;
pub const SYS_ptrace: u32 = 180;
pub const SYS_bpf_trace: u32 = 181;
pub const SYS_bpf_map_get: u32 = 182;
pub const SYS_link: u32 = 183;
pub const SYS_sigprocmask: u32 = 184;
pub const SYS_sigpending: u32 = 185;
pub const SYS_poll: u32 = 186;
pub const SYS_splice: u32 = 187;
pub const SYS_tee: u32 = 188;
pub const SYS_memfd_create: u32 = 189;
pub const SYS_memfd_seal: u32 = 190;
pub const SYS_ftruncate: u32 = 191;
pub const SYS_rename: u32 = 192;
pub const SYS_prlimit: u32 = 193;
pub const SYS_timerfd_create: u32 = 194;
pub const SYS_timerfd_settime: u32 = 195;
pub const SYS_fcntl: u32 = 196;
pub const SYS_dup3: u32 = 197;
pub const SYS_close_range: u32 = 198;
pub const SYS_sendfile: u32 = 199;
pub const SYS_epoll_create1: u32 = 200;
pub const SYS_epoll_ctl: u32 = 201;
pub const SYS_epoll_wait: u32 = 202;
pub const SYS_pidfd_open: u32 = 203;
pub const SYS_pidfd_send_signal: u32 = 204;
pub const SYS_getdents64: u32 = 205;
pub const SYS_access: u32 = 206;
pub const SYS_prctl: u32 = 207;
pub const SYS_set_tid_address: u32 = 208;
pub const SYS_waitid: u32 = 209;
pub const SYS_truncate: u32 = 210;
pub const SYS_utimens: u32 = 211;
pub const SYS_futimens: u32 = 212;
pub const SYS_renameat2: u32 = 213;
pub const SYS_readlink: u32 = 214;
pub const SYS_sched_yield: u32 = 215;
pub const SYS_nanosleep: u32 = 216;
pub const SYS_times: u32 = 217;
pub const SYS_uname: u32 = 218;
pub const SYS_getppid: u32 = 219;
pub const SYS_getuid: u32 = 220;
pub const SYS_getgid: u32 = 221;
pub const SYS_geteuid: u32 = 222;
pub const SYS_getegid: u32 = 223;
pub const SYS_sethostname: u32 = 224;
pub const SYS_gethostname: u32 = 225;
pub const SYS_getentropy: u32 = 226;
pub const SYS_getpriority: u32 = 227;
pub const SYS_setpriority: u32 = 228;
pub const SYS_pipe2: u32 = 229;
pub const SYS_statfs: u32 = 230;
pub const SYS_chmod: u32 = 231;
pub const SYS_fchmod: u32 = 232;
pub const SYS_eventfd: u32 = 233;
pub const EFD_SEMAPHORE: u32 = 1;
pub const EFD_CLOEXEC: u32 = 2;
pub const EFD_NONBLOCK: u32 = 4;
pub const SYS_chown: u32 = 234;
pub const SYS_fchown: u32 = 235;
pub const SYS_sched_getcpu: u32 = 236;
pub const SYS_getcwd: u32 = 237;
pub const SYS_openat: u32 = 238;
pub const SYS_unlinkat: u32 = 239;
pub const SYS_mkdirat: u32 = 240;
pub const SYS_fstatat: u32 = 241;
pub const SYS_socketpair: u32 = 242;
pub const SYS_clock_nanosleep: u32 = 243;
pub const SYS_clock_getres: u32 = 244;
pub const SYS_udp_send: u32 = 245;
pub const SYS_udp_recv: u32 = 246;
pub const SYS_raw_send: u32 = 247;
pub const SYS_raw_recv: u32 = 248;
pub const SYS_insmod: u32 = 249;
pub const SYS_rmmod: u32 = 250;
pub const SYS_sendfd: u32 = 251;
pub const SYS_recvfd: u32 = 252;
pub const SYS_inotify_init: u32 = 253;
pub const SYS_inotify_add_watch: u32 = 254;
pub const SYS_socket: u32 = 255;
pub const SYS_sock_bind: u32 = 256;
pub const SYS_sendto: u32 = 257;
pub const SYS_recvfrom: u32 = 258;
pub const SYS_connect: u32 = 259;
pub const SYS_sigaction: u32 = 260;
pub const SYS_sigqueue: u32 = 261;
pub const SYS_timer_create: u32 = 262;
pub const SYS_timer_settime: u32 = 263;
pub const SYS_timer_gettime: u32 = 264;
pub const SYS_timer_delete: u32 = 265;
pub const SYS_hpet: u32 = 266;
pub const SYS_ptsname: u32 = 267;
pub const SYS_oom: u32 = 268;
pub const SYS_sigaltstack: u32 = 269;
pub const SYS_clock_settime: u32 = 270;
pub const SYS_pidfd_getfd: u32 = 271;
pub const SYS_mlockall: u32 = 272;
pub const SYS_munlockall: u32 = 273;
pub const SYS_acpi: u32 = 274;
pub const SYS_aslr: u32 = 275;
pub const SYS_tcp_accept: u32 = 276;
pub const SYS_tcp_respond: u32 = 277;
pub const SYS_font: u32 = 278;
pub const SYS_loadimg: u32 = 279;
pub const SYS_msync: u32 = 280;
pub const SYS_fchmodat: u32 = 281;
pub const SYS_fchownat: u32 = 282;
pub const SYS_setsockopt: u32 = 283;
pub const SYS_getsockopt: u32 = 284;
pub const SYS_process_madvise: u32 = 285;
pub const SYS_faccessat2: u32 = 286;
pub const SYS_sched_setaffinity: u32 = 287;
pub const SYS_sched_getaffinity: u32 = 288;
pub const SYS_tcgetpgrp: u32 = 289;
pub const SYS_utimensat: u32 = 290;
pub const SYS_getsockname: u32 = 291;
pub const SYS_getpeername: u32 = 292;
pub const SYS_sigsuspend: u32 = 293;
pub const SYS_pause: u32 = 294;
pub const SYS_setitimer: u32 = 295;
pub const SYS_getitimer: u32 = 296;
pub const SYS_fsync: u32 = 297;
pub const SYS_fdatasync: u32 = 298;
pub const SYS_sync_file_range: u32 = 299;
pub const SYS_epoll_pwait: u32 = 300;
pub const SYS_inotify_rm_watch: u32 = 301;
pub const SYS_fsetxattr: u32 = 302;
pub const SYS_fgetxattr: u32 = 303;
pub const SYS_flistxattr: u32 = 304;
pub const SYS_fremovexattr: u32 = 305;
pub const SYS_tcflush: u32 = 306;
pub const SYS_tcdrain: u32 = 307;
pub const TCIFLUSH: u32 = 0;
pub const TCOFLUSH: u32 = 1;
pub const TCIOFLUSH: u32 = 2;
pub const SYS_mq_getattr: u32 = 308;
pub const SYS_mq_setattr: u32 = 309;
pub const SYS_pread: u32 = 310;
pub const SYS_pwrite: u32 = 311;
pub const SYS_ppoll: u32 = 312;
pub const SYS_readv: u32 = 313;
pub const SYS_writev: u32 = 314;
pub const SYS_sem_open: u32 = 315;
pub const SYS_sem_close: u32 = 316;
pub const SYS_sem_unlink: u32 = 317;
pub const SYS_sem_wait: u32 = 318;
pub const SYS_sem_trywait: u32 = 319;
pub const SYS_sem_post: u32 = 320;
pub const SYS_sem_getvalue: u32 = 321;
pub const SYS_msgctl: u32 = 322;
pub const SYS_shmctl: u32 = 323;
pub const SYS_preadv: u32 = 324;
pub const SYS_pwritev: u32 = 325;
pub const SYS_getsid: u32 = 326;
pub const SYS_symlinkat: u32 = 327;
pub const SYS_readlinkat: u32 = 328;
pub const SYS_select: u32 = 329;
pub const SYS_linkat: u32 = 330;
pub const SYS_fchdir: u32 = 331;
pub const SYS_dup: u32 = 332;
pub const SYS_sync: u32 = 333;
pub const SYS_sched_get_priority_max: u32 = 334;
pub const SYS_sched_get_priority_min: u32 = 335;
pub const SYS_shm_unlink: u32 = 336;
pub const SYS_sched_getscheduler: u32 = 337;
pub const SYS_sched_getparam: u32 = 338;
pub const SYS_sched_rr_get_interval: u32 = 339;
pub const SYS_mq_unlink: u32 = 340;
pub const SYS_insmod_path: u32 = 341;
pub const SYS_ws_open: u32 = 342;
pub const SYS_ws_exchange: u32 = 343;
pub const SYS_sha1: u32 = 344;
pub const SYS_ws_serve: u32 = 345;
pub const SYS_unix_shutdown: u32 = 346;
pub const SYS_unix_unlisten: u32 = 347;
pub const SYS_linux_run: u32 = 348;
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
#[derive(Debug, Copy, Clone)]
pub struct wl_layer {
    pub x: core::ffi::c_int,
    pub y: core::ffi::c_int,
    pub w: u32,
    pub h: u32,
    pub stride: u32,
    pub format: u32,
    pub px: *const u32,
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
pub struct mq_attr {
    pub mq_flags: core::ffi::c_long,
    pub mq_maxmsg: core::ffi::c_long,
    pub mq_msgsize: core::ffi::c_long,
    pub mq_curmsgs: core::ffi::c_long,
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
pub struct rlimit {
    pub rlim_cur: core::ffi::c_ulong,
    pub rlim_max: core::ffi::c_ulong,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct sembuf {
    pub sem_num: core::ffi::c_short,
    pub sem_op: core::ffi::c_short,
    pub sem_flg: core::ffi::c_short,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct fiemap_extent {
    pub fe_logical: core::ffi::c_ulong,
    pub fe_physical: core::ffi::c_ulong,
    pub fe_length: core::ffi::c_ulong,
    pub fe_flags: core::ffi::c_uint,
    pub _pad: core::ffi::c_uint,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct ru_timeval {
    pub tv_sec: core::ffi::c_long,
    pub tv_usec: core::ffi::c_long,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct rusage {
    pub ru_utime: ru_timeval,
    pub ru_stime: ru_timeval,
    pub ru_maxrss: core::ffi::c_long,
    pub ru_minflt: core::ffi::c_long,
    pub ru_majflt: core::ffi::c_long,
    pub ru_nvcsw: core::ffi::c_long,
    pub ru_nivcsw: core::ffi::c_long,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct tms {
    pub tms_utime: core::ffi::c_long,
    pub tms_stime: core::ffi::c_long,
    pub tms_cutime: core::ffi::c_long,
    pub tms_cstime: core::ffi::c_long,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct statvfs {
    pub f_bsize: core::ffi::c_ulong,
    pub f_frsize: core::ffi::c_ulong,
    pub f_blocks: core::ffi::c_ulong,
    pub f_bfree: core::ffi::c_ulong,
    pub f_bavail: core::ffi::c_ulong,
    pub f_files: core::ffi::c_ulong,
    pub f_ffree: core::ffi::c_ulong,
    pub f_namemax: core::ffi::c_ulong,
}
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct utsname {
    pub sysname: [core::ffi::c_char; 65usize],
    pub nodename: [core::ffi::c_char; 65usize],
    pub release: [core::ffi::c_char; 65usize],
    pub version: [core::ffi::c_char; 65usize],
    pub machine: [core::ffi::c_char; 65usize],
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
