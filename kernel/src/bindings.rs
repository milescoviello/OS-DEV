mod types;
pub use types::*;

unsafe extern "C" {
    pub fn acpi_init();
    pub fn acpi_s5_values() -> core::ffi::c_int;
    pub fn acpi_poweroff();
    pub fn acpi_reboot();
    pub fn aml_count(type_: core::ffi::c_int) -> core::ffi::c_int;
    pub fn aml_has(seg4: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn aml_eval_s5() -> core::ffi::c_long;
    pub fn aes128_ctr(data: *mut u8, len: usize, key: *const u8, nonce: *const u8);
    pub fn ahci_init() -> core::ffi::c_int;
    pub fn ahci_selftest();
    pub fn app_spawn_named(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn app_spawn_named_arg(name: *const core::ffi::c_char, arg: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn app_spawn_jailed(
        name: *const core::ffi::c_char, promises: u32, path: *const core::ffi::c_char,
    ) -> core::ffi::c_int;
    pub fn app_getarg(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_list_names(buf: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_spawn_from_file(path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn app_spawn_linux_from_file(path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub static mut g_lx_keytrace: core::ffi::c_int;
    pub static mut g_lx_out_log: core::ffi::c_int;
    pub fn app_write_to(dest: *mut app_t, buf: *const core::ffi::c_char, len: core::ffi::c_uint);
    pub fn app_last_spawn_pid() -> core::ffi::c_int;
    pub fn app_state_of(pid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_dump_threads(pid: core::ffi::c_int);
    pub fn app_count_lx_syscall(nr: core::ffi::c_ulong);
    pub fn app_stall_watchdog();
    pub fn app_open_console_alias() -> core::ffi::c_int;
    pub fn app_out_to_of(a: *mut app_t) -> *mut app_t;
    pub fn app_pid_of(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_console_size(cols: *mut core::ffi::c_int, rows: *mut core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_out_to() -> *mut app_t;
    pub fn app_spawn_linux_from_file_arg(
        path: *const core::ffi::c_char, arg: *const core::ffi::c_char,
    ) -> core::ffi::c_int;
    pub fn app_spawn_linux_from_file_argv(
        path: *const core::ffi::c_char, args: *const *const core::ffi::c_char, n: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_spawn_linux_for(
        a: *mut app_t, path: *const core::ffi::c_char, args: *const *const core::ffi::c_char, n: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_set_env(variable: *const core::ffi::c_char);
    pub fn app_run_linux_sync(
        path: *const core::ffi::c_char, args: *const *const core::ffi::c_char, n: core::ffi::c_int,
        timeout_ms: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_execve_linux(
        r: *mut registers, path: *const core::ffi::c_char, argv: *const *const core::ffi::c_char,
        envp: *const *const core::ffi::c_char,
    ) -> core::ffi::c_long;
    pub fn app_take_pending() -> *mut app_t;
    pub fn app_browse(url: *const core::ffi::c_char);
    pub fn app_take_browse(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_title(a: *mut app_t) -> *const core::ffi::c_char;
    pub fn app_prctl(option: core::ffi::c_int, arg2: u64) -> core::ffi::c_long;
    pub fn app_set_tid_address(tidptr: u64) -> core::ffi::c_long;
    pub fn app_waitid(
        idtype: core::ffi::c_int, id: core::ffi::c_int, si: *mut siginfo, options: core::ffi::c_int,
    ) -> core::ffi::c_long;
    pub fn app_cr3(a: *mut app_t) -> u64;
    pub fn app_self_faults(minflt: *mut u64, majflt: *mut u64);
    pub fn app_nfd_max() -> core::ffi::c_int;
    pub fn app_stack_bytes() -> u64;
    pub fn app_proc_max() -> core::ffi::c_int;
    pub fn app_vma_count(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_vma_info(
        a: *mut app_t, i: core::ffi::c_int, start: *mut u64, len: *mut u64, prot: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_io_account(is_write: core::ffi::c_int, n: core::ffi::c_long);
    pub fn app_alive(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_shows_caret(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_reap(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_slot_max() -> core::ffi::c_int;
    pub fn app_exited_slot(i: core::ffi::c_int) -> *mut app_t;
    pub fn app_request_kill(a: *mut app_t);
    pub fn app_kill_check();
    pub fn app_dirty_clear(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_sys_pollkey() -> core::ffi::c_int;
    pub fn app_render(a: *mut app_t, px: core::ffi::c_int, py: core::ffi::c_int, focused: core::ffi::c_int);
    pub fn app_key(a: *mut app_t, c: core::ffi::c_char);
    pub fn app_sel_begin(a: *mut app_t, row: core::ffi::c_int, col: core::ffi::c_int);
    pub fn app_sel_extend(a: *mut app_t, row: core::ffi::c_int, col: core::ffi::c_int);
    pub fn app_sel_commit(a: *mut app_t);
    pub fn app_sel_clear(a: *mut app_t);
    pub fn app_sel_word(a: *mut app_t, row: core::ffi::c_int, col: core::ffi::c_int);
    pub fn app_scroll_frac(a: *mut app_t, num: core::ffi::c_int, den: core::ffi::c_int);
    pub fn app_paste(a: *mut app_t);
    pub fn clip_set(s: *const core::ffi::c_char, n: core::ffi::c_int);
    pub fn clip_get(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_cols() -> core::ffi::c_int;
    pub fn app_rows() -> core::ffi::c_int;
    pub fn app_grid_cols(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_grid_rows(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_set_grid(a: *mut app_t, cols: core::ffi::c_int, rows: core::ffi::c_int);
    pub fn app_sys_write(buf: *const core::ffi::c_char, len: core::ffi::c_uint);
    pub fn app_sys_read(buf: *mut core::ffi::c_char, max: core::ffi::c_uint) -> core::ffi::c_int;
    pub fn app_tcgetattr(t: *mut termios) -> core::ffi::c_int;
    pub fn app_tcsetattr(t: *const termios) -> core::ffi::c_int;
    pub fn app_tcflush(queue_selector: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_tcdrain() -> core::ffi::c_int;
    pub fn app_sys_getpid() -> core::ffi::c_int;
    pub fn app_sys_getppid() -> core::ffi::c_int;
    pub fn app_chdir_track(rel: *const core::ffi::c_char);
    pub fn app_getcwd(buf: *mut core::ffi::c_char, max: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn app_cwd_str(a: *mut app_t) -> *const core::ffi::c_char;
    pub fn app_exe_str(a: *mut app_t) -> *const core::ffi::c_char;
    pub fn app_pipe2(out: *mut core::ffi::c_int, flags: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_unix_send_fd(sockfd: core::ffi::c_int, fd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_unix_txroom(sockfd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_unix_recv_fd(sockfd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_scm_send(ep: core::ffi::c_int, fd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_scm_recv(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_scm_take_memfd_idx(
        ep: core::ffi::c_int, base: *mut *mut core::ffi::c_void, size: *mut core::ffi::c_ulong,
        idx: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn memory_file_reserve(idx: core::ffi::c_int, size: core::ffi::c_ulong) -> core::ffi::c_int;
    pub fn memory_file_frame(idx: core::ffi::c_int, off: core::ffi::c_ulong) -> u64;
    pub fn memory_files_grown() -> core::ffi::c_ulong;
    pub fn memory_files_start();
    pub fn memory_files_selftest();
    pub fn app_memfd_obj_info(
        idx: core::ffi::c_int, base: *mut *mut core::ffi::c_void, size: *mut core::ffi::c_ulong,
        cap: *mut core::ffi::c_ulong,
    ) -> core::ffi::c_int;
    pub fn app_memfd_obj_ref(idx: core::ffi::c_int);
    pub fn app_memfd_obj_unref(idx: core::ffi::c_int);
    pub fn app_sock_getopt(
        fd: core::ffi::c_int, level: core::ffi::c_int, opt: core::ffi::c_int, out: *mut core::ffi::c_void,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_sock_setopt(
        fd: core::ffi::c_int, level: core::ffi::c_int, opt: core::ffi::c_int, in_: *const core::ffi::c_void,
        len: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_unix_peek_fd(sockfd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_live_pids(out: *mut core::ffi::c_int, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_thread_count(pid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_biggest_pid() -> core::ffi::c_int;
    pub fn app_wait_summary(pid: core::ffi::c_int);
    pub fn app_scm_capacity() -> core::ffi::c_int;
    pub fn app_fault_kinds(maj: *mut u64, min: *mut u64, cow: *mut u64, spur: *mut u64, repairs: *mut u64);
    pub fn mappings_test_library_address();
    pub fn app_memfd_mapper_at(
        mfd: core::ffi::c_int, off: core::ffi::c_ulong, out_va: *mut u64, out_phys: *mut u64,
    ) -> core::ffi::c_int;
    pub fn app_scm_give_kernel_memfd(
        ep: core::ffi::c_int, name: *const core::ffi::c_char, data: *const core::ffi::c_void, len: core::ffi::c_ulong,
    ) -> core::ffi::c_int;
    pub fn app_eventfd_create(initval: core::ffi::c_uint, flags: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_inotify_init() -> core::ffi::c_int;
    pub fn app_inotify_add(
        fd: core::ffi::c_int, path: *const core::ffi::c_char, mask: core::ffi::c_uint,
    ) -> core::ffi::c_int;
    pub fn app_inotify_rm(fd: core::ffi::c_int, wd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_socket(domain: core::ffi::c_int, type_: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_unix_bind(fd: core::ffi::c_int, path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn app_unix_listen(fd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_unix_accept(fd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_unix_connect(fd: core::ffi::c_int, path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn app_unix_shutdown(fd: core::ffi::c_int, how: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_unix_socketpair(out: *mut core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_sock_bind(fd: core::ffi::c_int, port: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_sock_localaddr(
        fd: core::ffi::c_int, ip: *mut core::ffi::c_uchar, port: *mut core::ffi::c_ushort,
    ) -> core::ffi::c_int;
    pub fn app_sock_peeraddr(
        fd: core::ffi::c_int, ip: *mut core::ffi::c_uchar, port: *mut core::ffi::c_ushort,
    ) -> core::ffi::c_int;
    pub fn app_sendto(
        fd: core::ffi::c_int, ip: *const core::ffi::c_uchar, port: core::ffi::c_int, buf: *const core::ffi::c_void,
        len: core::ffi::c_int,
    ) -> core::ffi::c_long;
    pub fn app_recvfrom(
        fd: core::ffi::c_int, buf: *mut core::ffi::c_void, max: core::ffi::c_int, srcip: *mut core::ffi::c_uchar,
        srcport: *mut core::ffi::c_ushort,
    ) -> core::ffi::c_long;
    pub fn app_connect(fd: core::ffi::c_int, ip: *const core::ffi::c_uchar, port: core::ffi::c_int)
    -> core::ffi::c_int;
    pub fn app_setsockopt(
        fd: core::ffi::c_int, level: core::ffi::c_int, optname: core::ffi::c_int, val: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_getsockopt(
        fd: core::ffi::c_int, level: core::ffi::c_int, optname: core::ffi::c_int, val: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_getsockname(fd: core::ffi::c_int, out: *mut core::ffi::c_uchar) -> core::ffi::c_int;
    pub fn app_getpeername(fd: core::ffi::c_int, out: *mut core::ffi::c_uchar) -> core::ffi::c_int;
    pub fn app_sbrk(inc: core::ffi::c_long) -> u64;
    pub fn app_heap_base() -> u64;
    pub fn app_set_break(addr: u64);
    pub fn app_mmap(len: u64) -> u64;
    pub fn app_mmap_fixed(addr: u64, len: u64) -> u64;
    pub fn app_mmap_huge(len: u64) -> u64;
    pub fn app_mmap_file(path: *const core::ffi::c_char, len: u64, shared: core::ffi::c_int) -> u64;
    pub fn app_mmap_file_at(
        path: *const core::ffi::c_char, addr: u64, len: u64, off: u64, shared: core::ffi::c_int,
    ) -> u64;
    pub fn app_msync(addr: u64, len: u64) -> core::ffi::c_int;
    pub fn app_clone(r: *mut registers, fn_: u64, stack: u64, arg: u64) -> core::ffi::c_long;
    pub fn app_thread_exit();
    pub fn app_gettid() -> core::ffi::c_int;
    pub fn app_join(tid: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_ringbuf(len: u64) -> u64;
    pub fn app_mprotect(addr: u64, len: u64, prot: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_munmap(addr: u64, len: u64) -> core::ffi::c_int;
    pub fn app_mremap(old_addr: u64, old_len: u64, new_len: u64, flags: core::ffi::c_int) -> u64;
    pub fn app_mseal(addr: u64, len: u64) -> core::ffi::c_int;
    pub fn app_uffd_register(addr: u64, len: u64) -> core::ffi::c_int;
    pub fn app_uffd_read() -> core::ffi::c_long;
    pub fn app_uffd_copy(addr: u64, data: *const core::ffi::c_void, len: u64) -> core::ffi::c_int;
    pub fn app_madvise(addr: u64, len: u64, advice: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_process_madvise(
        pidfd: core::ffi::c_int, addr: u64, len: u64, advice: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_mincore(addr: u64, len: u64, vec: *mut u8) -> core::ffi::c_int;
    pub fn app_mlock(addr: u64, len: u64) -> core::ffi::c_int;
    pub fn app_munlock(addr: u64, len: u64) -> core::ffi::c_int;
    pub fn app_mlockall(flags: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_munlockall() -> core::ffi::c_int;
    pub fn app_swap_out(addr: u64, len: u64) -> core::ffi::c_int;
    pub fn app_shm_open(name: *const core::ffi::c_char, size: u64) -> u64;
    pub fn app_shm_fd(
        name: *const core::ffi::c_char, o_creat: core::ffi::c_int, o_excl: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_shm_unlink(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn app_futex(
        uaddr: u64, op: core::ffi::c_int, val: core::ffi::c_int, timeout_ms: core::ffi::c_long,
    ) -> core::ffi::c_long;
    pub fn app_fork(r: *mut registers) -> core::ffi::c_long;
    pub fn app_clone_linux(
        r: *mut registers, flags: core::ffi::c_ulong, stack: u64, ptid: u64, ctid: u64, tls: u64,
    ) -> core::ffi::c_long;
    pub fn app_futex_dump();
    pub fn app_is_main_thread() -> core::ffi::c_int;
    pub fn app_fork_at(r: *mut registers, child_rsp: u64) -> core::ffi::c_long;
    pub fn app_vfork_at(r: *mut registers, child_rsp: u64) -> core::ffi::c_long;
    pub fn app_process_vm_read(pid: core::ffi::c_int, raddr: u64, own: u64, len: u64) -> core::ffi::c_long;
    pub fn app_process_vm_write(pid: core::ffi::c_int, raddr: u64, own: u64, len: u64) -> core::ffi::c_long;
    pub fn app_setrlimit(resource: core::ffi::c_int, val: u64) -> core::ffi::c_int;
    pub fn app_getrlimit(resource: core::ffi::c_int) -> u64;
    pub fn app_prlimit(
        pid: core::ffi::c_int, resource: core::ffi::c_int, newval: u64, do_set: core::ffi::c_int,
    ) -> core::ffi::c_long;
    pub fn app_exec(
        r: *mut registers, name: *const core::ffi::c_char, arg: *const core::ffi::c_char,
    ) -> core::ffi::c_long;
    pub fn app_singlestep(r: *mut registers, n: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_seccomp_arm(nr: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_seccomp_traps(a: *mut app_t, nr: u64) -> core::ffi::c_int;
    pub fn app_seccomp_notify(
        a: *mut app_t, nr: u64, a1: u64, a2: u64, a3: u64, run_real: *mut core::ffi::c_int,
    ) -> core::ffi::c_long;
    pub fn app_seccomp_wait(childpid: core::ffi::c_int, ev4: *mut u64) -> core::ffi::c_long;
    pub fn app_seccomp_reply(
        childpid: core::ffi::c_int, run_real: core::ffi::c_int, retval: core::ffi::c_long,
    ) -> core::ffi::c_long;
    pub fn app_ptrace(req: core::ffi::c_long, pid: core::ffi::c_int, addr: u64, data: u64) -> core::ffi::c_long;
    pub fn app_trace_on_signal(a: *mut app_t, signo: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_signalfd(mask: u32) -> core::ffi::c_long;
    pub fn app_signal_set(signo: core::ffi::c_int, handler: u64, restorer: u64);
    pub fn app_sigaction(signo: core::ffi::c_int, handler: u64, restorer: u64, flags: u32);
    pub fn app_sigaction_full(signo: core::ffi::c_int, handler: u64, restorer: u64, flags: u32, samask: u64);
    pub fn app_sig_handler_of(signo: core::ffi::c_int) -> u64;
    pub fn app_sig_flags_of(signo: core::ffi::c_int) -> u32;
    pub fn app_sig_restorer_of() -> u64;
    pub fn app_sig_mask_of(signo: core::ffi::c_int) -> u64;
    pub fn app_sigreturn(r: *mut registers);
    pub fn app_request_signal(a: *mut app_t, signo: core::ffi::c_int);
    pub fn app_raise_signal_to(pid: core::ffi::c_int, signo: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_raise_signal_to_thread(
        pid: core::ffi::c_int, tid: core::ffi::c_int, signo: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_sigprocmask(how: core::ffi::c_int, set: u64) -> u64;
    pub fn app_sigpending() -> u64;
    pub fn app_signal_deliverable() -> core::ffi::c_int;
    pub fn app_sigsuspend(r: *mut registers, mask: u64) -> core::ffi::c_long;
    pub fn app_pause(r: *mut registers) -> core::ffi::c_long;
    pub fn app_sigqueue(pid: core::ffi::c_int, signo: core::ffi::c_int, value: u64) -> core::ffi::c_int;
    pub fn app_timer_create(signo: core::ffi::c_int, value: u64) -> core::ffi::c_long;
    pub fn app_timer_settime(
        id: core::ffi::c_int, abs: core::ffi::c_int, value_ms: u64, interval_ms: u64,
    ) -> core::ffi::c_long;
    pub fn app_timer_gettime(id: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_timer_delete(id: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_setpgid(pid: core::ffi::c_int, pgid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_getpgid(pid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_getsid(pid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_setsid() -> core::ffi::c_int;
    pub fn app_tcsetpgrp(pgid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_tcgetpgrp() -> core::ffi::c_int;
    pub fn app_killpg(pgid: core::ffi::c_int, signo: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_fd_read(fd: core::ffi::c_int, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong)
    -> core::ffi::c_long;
    pub fn app_fd_write(
        fd: core::ffi::c_int, buf: *const core::ffi::c_void, len: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn app_termios_get(ifl: *mut u32, ofl: *mut u32, cfl: *mut u32, lfl: *mut u32, cc: *mut u8)
    -> core::ffi::c_int;
    pub fn app_termios_set(ifl: u32, ofl: u32, cfl: u32, lfl: u32, cc: *const u8) -> core::ffi::c_int;
    pub fn app_fd_port(fd: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_inet_bind(fd: core::ffi::c_int, port: u16) -> core::ffi::c_int;
    pub fn app_inet_listen(fd: core::ffi::c_int, backlog: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_inet_accept(fd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_net_stall_watch();
    pub static mut g_net_trace: core::ffi::c_int;
    pub fn app_fd_nonblock(fd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_fd_set_nonblock(fd: core::ffi::c_int, on: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_mmap_drm(fd: core::ffi::c_int, len: u64, off: u64) -> u64;
    pub fn app_fd_obj(fd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_fd_type(fd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_memfd_size(fd: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_mmap_hint(addr: u64, len: u64) -> u64;
    pub fn app_set_next_env(e: *const core::ffi::c_char);
    pub fn app_set_next_cwd(p: *const core::ffi::c_char);
    pub fn app_current_pid() -> core::ffi::c_int;
    pub fn app_fd_set_cloexec(fd: core::ffi::c_int, on: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_fd_nread(fd: core::ffi::c_int, out: *mut core::ffi::c_long) -> core::ffi::c_int;
    pub fn app_console_nread() -> core::ffi::c_long;
    pub fn app_pread(
        fd: core::ffi::c_int, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong, off: core::ffi::c_long,
    ) -> core::ffi::c_long;
    pub fn app_pwrite(
        fd: core::ffi::c_int, buf: *const core::ffi::c_void, len: core::ffi::c_ulong, off: core::ffi::c_long,
    ) -> core::ffi::c_long;
    pub fn app_fd_close(fd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_dup2(oldfd: core::ffi::c_int, newfd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_fd_is_redirected(a: *mut app_t, fd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_fd_ready(a: *mut app_t, fd: core::ffi::c_int, events: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_splice(in_fd: core::ffi::c_int, out_fd: core::ffi::c_int, len: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn app_tee(in_fd: core::ffi::c_int, out_fd: core::ffi::c_int, len: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn app_memfd_create(name: *const core::ffi::c_char, flags: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_memfd_seal(fd: core::ffi::c_int, add: core::ffi::c_uint) -> core::ffi::c_long;
    pub fn app_ftruncate(fd: core::ffi::c_int, len: core::ffi::c_long) -> core::ffi::c_long;
    pub fn app_mmap_memfd_ex(
        fd: core::ffi::c_int, len: u64, off: u64, prot: core::ffi::c_int, priv_: core::ffi::c_int,
    ) -> u64;
    pub fn app_fsync(fd: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_timerfd_create() -> core::ffi::c_int;
    pub fn app_timerfd_settime(
        fd: core::ffi::c_int, delay_ms: core::ffi::c_long, interval_ms: core::ffi::c_long,
    ) -> core::ffi::c_long;
    pub fn app_timerfd_remaining_ms(fd: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_timerfd_set_realtime(fd: core::ffi::c_int, on: core::ffi::c_int);
    pub fn app_timerfd_is_realtime(fd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_timerfd_interval_ms(fd: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_fcntl(fd: core::ffi::c_int, cmd: core::ffi::c_int, arg: core::ffi::c_long) -> core::ffi::c_long;
    pub fn app_dup3(oldfd: core::ffi::c_int, newfd: core::ffi::c_int, flags: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_close_range(lo: core::ffi::c_uint, hi: core::ffi::c_uint, flags: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_sendfile(
        out_fd: core::ffi::c_int, in_fd: core::ffi::c_int, off: *mut core::ffi::c_long, count: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn app_fd_is_open(fd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn descriptors_report(pid: core::ffi::c_int, why: *const core::ffi::c_char);
    pub fn descriptors_report_one(fd: core::ffi::c_int);
    pub fn descriptor_path(fd: core::ffi::c_int, out: *mut core::ffi::c_char) -> *const core::ffi::c_char;
    pub fn app_pidfd_open(pid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_pidfd_send_signal(pidfd: core::ffi::c_int, sig: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_pidfd_getfd(pidfd: core::ffi::c_int, targetfd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_aslr_base(pid: core::ffi::c_int) -> u64;
    pub fn app_getdents64(buf: u64, max: core::ffi::c_ulong, start: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_epoll_create() -> core::ffi::c_int;
    pub fn app_epoll_ctl(
        epfd: core::ffi::c_int, op: core::ffi::c_int, fd: core::ffi::c_int, events: core::ffi::c_uint,
        data: core::ffi::c_ulong,
    ) -> core::ffi::c_int;
    pub fn app_epoll_check(
        epfd: core::ffi::c_int, out: *mut epoll_event, maxevents: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_open(path: *const core::ffi::c_char, flags: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_pts_number(fd: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_oom(cmd: core::ffi::c_int, arg: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_sigaltstack(ss_sp: u64, ss_size: u64) -> core::ffi::c_long;
    pub fn app_lseek(fd: core::ffi::c_int, off: core::ffi::c_long, whence: core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_utimens(
        path: *const core::ffi::c_char, atime: core::ffi::c_long, mtime: core::ffi::c_long,
    ) -> core::ffi::c_long;
    pub fn app_futimens(fd: core::ffi::c_int, atime: core::ffi::c_long, mtime: core::ffi::c_long) -> core::ffi::c_long;
    pub fn app_mkfifo(path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn app_fifo_open(path: *const core::ffi::c_char, write: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_seccomp_filter_install(prog: *const core::ffi::c_void, n: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_seccomp_filter_active(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_seccomp_filter_check(a: *mut app_t, nr: u64, a0: u64, a1: u64, a2: u64) -> core::ffi::c_long;
    pub fn app_deliver_pending(r: *mut registers) -> core::ffi::c_int;
    pub fn app_set_alarm(ticks: u64);
    pub fn app_setitimer(delay_ticks: u64, interval_ticks: u64);
    pub fn app_getitimer(remain_ticks: *mut u64, interval_ticks: *mut u64);
    pub fn app_is_traced(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_gfx_init(w: core::ffi::c_int, h: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_gfx_blit(pixels: *const u32) -> core::ffi::c_int;
    pub fn app_gfx_get(
        a: *mut app_t, buf: *mut *mut u32, w: *mut core::ffi::c_int, h: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_set_rawkb(on: core::ffi::c_int);
    pub fn app_set_caret(on: core::ffi::c_int);
    pub fn app_caret_hidden(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_get_rawkb(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_key_raw(a: *mut app_t, ev: core::ffi::c_ushort);
    pub fn app_sys_getkbevent() -> core::ffi::c_int;
    pub fn app_set_mouse(a: *mut app_t, x: core::ffi::c_int, y: core::ffi::c_int, btn: core::ffi::c_int);
    pub fn app_get_mouse() -> core::ffi::c_long;
    pub fn app_add_mouse_rel(a: *mut app_t, dx: core::ffi::c_int, dy: core::ffi::c_int);
    pub fn app_get_mouse_rel() -> core::ffi::c_long;
    pub fn app_sys_clear();
    pub fn app_setcolor(idx: core::ffi::c_int);
    pub fn app_sys_exit(code: core::ffi::c_int);
    pub fn app_waitpid(pid: core::ffi::c_int, status: *mut core::ffi::c_int) -> core::ffi::c_long;
    pub fn app_wait4_sig(
        pid: core::ffi::c_int, status: *mut core::ffi::c_int, killsig: *mut core::ffi::c_int, nohang: core::ffi::c_int,
    ) -> core::ffi::c_long;
    pub fn app_note_kill_sig(sig: core::ffi::c_int);
    pub fn app_current() -> *mut app_t;
    pub fn app_pledge(a: *mut app_t, mask: u32) -> core::ffi::c_int;
    pub fn app_is_pledged(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_promises(a: *mut app_t) -> u32;
    pub fn app_pledge_parse(s: *const core::ffi::c_char, out: *mut u32) -> core::ffi::c_int;
    pub fn app_unveil(a: *mut app_t, path: *const core::ffi::c_char, perms: u32) -> core::ffi::c_int;
    pub fn app_unveil_parse(perms: *const core::ffi::c_char) -> u32;
    pub fn app_unveil_ok(
        a: *mut app_t, path: *const core::ffi::c_char, need_write: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_sys_history(buf: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn ata_read(lba: u32, count: u8, buf: *mut core::ffi::c_void) -> core::ffi::c_int;
    pub fn ata_write(lba: u32, count: u8, buf: *const core::ffi::c_void) -> core::ffi::c_int;
    pub fn ata_cache_flush();
    pub fn ata_cache_selftest();
    pub fn ata_dma_selftest();
    pub fn ata_lba48_selftest();
    pub fn ata_diskbench();
    pub fn ata_io_stats(cmds: *mut u64, sectors: *mut u64, hits: *mut u64, cyc_xfer: *mut u64, cyc_hit: *mut u64);
    pub fn ata_dma_commands() -> u64;
    pub fn ata_error_counts(retries: *mut u64, failures: *mut u64);
    pub fn ata_last_failure(
        stage: *mut core::ffi::c_uint, status: *mut core::ffi::c_uint, error: *mut core::ffi::c_uint,
    );
    pub fn ata_fail_stage_name() -> *const core::ffi::c_char;
    pub fn atapi_selftest();
    pub fn audio_init() -> core::ffi::c_int;
    pub fn audio_name() -> *const core::ffi::c_char;
    pub fn audio_selftest();
    pub fn audio_play(frames: *const i16, nframes: core::ffi::c_int);
    pub fn audio_play_wav(data: *const u8, len: core::ffi::c_int) -> core::ffi::c_int;
    pub fn audio_play_wav_bg(data: *const u8, len: core::ffi::c_int) -> core::ffi::c_int;
    pub fn audio_stop_bg();
    pub fn audio_stream_write(frames: *const i16, nframes: core::ffi::c_int) -> core::ffi::c_int;
    pub fn audio_stream_avail() -> core::ffi::c_int;
    pub fn bcache_init();
    pub fn bcache_selftest();
    pub fn partition_enumerate();
    pub fn blockdev_init() -> core::ffi::c_int;
    pub fn blockdev_read(i: core::ffi::c_int, lba: u64, count: u32, buf: *mut core::ffi::c_void) -> core::ffi::c_int;
    pub fn blockdev_write(i: core::ffi::c_int, lba: u64, count: u32, buf: *const core::ffi::c_void)
    -> core::ffi::c_int;
    pub fn blockdev_fail_why() -> *const core::ffi::c_char;
    pub fn blockdev_fail_operands(dev: *mut core::ffi::c_int, lba: *mut u64, count: *mut u32, cap: *mut u64);
    pub fn blockdev_selftest();
    pub fn blockdev_readers_check();
    pub fn blockdev_enumerate();
    pub fn blockdev_format(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn blockdev_mount_count() -> core::ffi::c_int;
    pub fn blockdev_mount_errors() -> core::ffi::c_ulong;
    pub fn blockdev_mount_last_error() -> *const core::ffi::c_char;
    pub fn blockdev_mount_paths_report();
    pub fn blockdev_mounts_format(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn blockdev_losetup(data: *mut u8, len: u64) -> core::ffi::c_int;
    pub fn bpf_run_prog(prog: *const bpf_insn, n: core::ffi::c_int, ctx: *const bpf_ctx) -> core::ffi::c_long;
    pub fn bpf_verify(in_: *const bpf_insn, n: core::ffi::c_int) -> core::ffi::c_int;
    pub fn bpf_jit_selftest();
    pub fn bpf_trace_load(prog: *const core::ffi::c_void, bytes: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn bpf_trace_loaded() -> core::ffi::c_int;
    pub fn bpf_trace_run(ctx: *const bpf_ctx) -> core::ffi::c_long;
    pub fn bpf_map_get(idx: core::ffi::c_uint) -> u64;
    pub fn syscall_histogram_format(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn cas_store(data: *const core::ffi::c_void, len: u32, out_hash: *mut u8) -> core::ffi::c_int;
    pub fn cas_fetch(hash: *const u8, out: *mut core::ffi::c_void, max: u32) -> core::ffi::c_long;
    pub fn console_init();
    pub fn console_write(s: *const core::ffi::c_char);
    pub fn console_write_n(s: *const core::ffi::c_char, n: core::ffi::c_ulong);
    pub fn console_enable_gfx();
    pub fn console_gfx_release();
    pub fn kprintf(fmt: *const core::ffi::c_char, ...);
    pub fn console_selftest();
    pub fn console_in_panic() -> core::ffi::c_int;
    pub fn console_panic_selftest();
    pub fn desktop_wallpaper_sample(x: core::ffi::c_int, y: core::ffi::c_int) -> u32;
    pub fn dm_selftest();
    pub fn ehci_init() -> core::ffi::c_int;
    pub fn ehci_selftest();
    pub fn fanfs_serve() -> core::ffi::c_long;
    pub fn fanfs_wait(namebuf: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_long;
    pub fn fanfs_provide(content: *const core::ffi::c_void, len: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn fat32_mount() -> core::ffi::c_int;
    pub fn fat32_journal_selftest();
    pub fn journal_selftest();
    pub fn fb_width() -> core::ffi::c_int;
    pub fn fb_height() -> core::ffi::c_int;
    pub fn fb_pixel(x: core::ffi::c_int, y: core::ffi::c_int, color: u32);
    pub fn fb_fill_rect(x: core::ffi::c_int, y: core::ffi::c_int, w: core::ffi::c_int, h: core::ffi::c_int, color: u32);
    pub fn fb_glyph(x: core::ffi::c_int, y: core::ffi::c_int, c: core::ffi::c_char, fg: u32, bg: u32);
    pub fn fbcon_putc(c: core::ffi::c_char);
    pub fn flock_op(path: *const core::ffi::c_char, pid: core::ffi::c_int, op: core::ffi::c_int) -> core::ffi::c_int;
    pub fn flock_release_pid(pid: core::ffi::c_int);
    pub fn rlock_set(
        path: *const core::ffi::c_char, pid: core::ffi::c_int, type_: core::ffi::c_int, start: core::ffi::c_long,
        len: core::ffi::c_long, can_block: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn rlock_get(
        path: *const core::ffi::c_char, pid: core::ffi::c_int, type_: core::ffi::c_int, start: core::ffi::c_long,
        len: core::ffi::c_long, out_pid: *mut core::ffi::c_int, out_type: *mut core::ffi::c_int,
        out_start: *mut core::ffi::c_long, out_len: *mut core::ffi::c_long,
    ) -> core::ffi::c_int;
    pub fn floppy_init() -> core::ffi::c_int;
    pub fn floppy_selftest();
    pub fn fpu_init();
    pub fn gdbstub_arm();
    pub fn gdbstub_armed() -> core::ffi::c_int;
    pub fn gdt_init();
    pub fn hpet_init();
    pub fn hpet_present() -> core::ffi::c_int;
    pub fn hpet_hz() -> u64;
    pub fn hpet_counter() -> u64;
    pub fn hpet_ns() -> u64;
    pub fn inflate(
        src: *const u8, srclen: core::ffi::c_int, dst: *mut u8, dstcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn gz_deflate(
        src: *const u8, len: core::ffi::c_int, out: *mut u8, outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn interrupts_init();
    pub fn interrupts_enable();
    pub fn interrupts_disable();
    pub fn irq_install_handler(line: u8, handler: irq_handler_fn);
    pub fn irq_route_ioapic(line: u8);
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
    pub static ksyms: [ksym; 0usize];
    pub static ksyms_count: core::ffi::c_int;
    pub fn backtrace(rip: core::ffi::c_ulong, rbp: core::ffi::c_ulong);
    pub fn linux_abi_init_this_cpu();
    pub fn linux_abi_set_kernel_rsp(cpu: core::ffi::c_int, rsp: u64);
    pub fn lx_trace_dump_last(why: *const core::ffi::c_char, want: core::ffi::c_ulong);
    pub fn lx_trace_dump_fault();
    pub fn lx_trace_dump_addr(why: *const core::ffi::c_char, addr: core::ffi::c_ulong);
    pub fn lx_user_backtrace(r: *mut registers);
    pub fn lx_syscalls_made() -> core::ffi::c_ulong;
    pub fn lx_syscall_name(nr: core::ffi::c_ulong) -> *const core::ffi::c_char;
    pub fn lx_trace_dump_pid(why: *const core::ffi::c_char, want: core::ffi::c_ulong, only_pid: core::ffi::c_int);
    pub fn measure_init();
    pub fn measure_extend(
        pcr: core::ffi::c_int, data: *const core::ffi::c_void, len: u64, name: *const core::ffi::c_char,
    );
    pub fn module_load_named(
        image: *const core::ffi::c_void, len: core::ffi::c_ulong, name: *const core::ffi::c_char,
    ) -> core::ffi::c_long;
    pub fn module_load_builtin() -> core::ffi::c_long;
    pub fn module_selftest();
    pub fn module_unload(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn mouse_init();
    pub fn mouse_x() -> core::ffi::c_int;
    pub fn mouse_y() -> core::ffi::c_int;
    pub fn mouse_buttons() -> core::ffi::c_int;
    pub fn mouse_read_rel(dx: *mut core::ffi::c_int, dy: *mut core::ffi::c_int);
    pub fn mouse_read_wheel() -> core::ffi::c_int;
    pub fn mouse_paint_at(x: core::ffi::c_int, y: core::ffi::c_int);
    pub fn mouse_cursor_w() -> core::ffi::c_int;
    pub fn mouse_cursor_h() -> core::ffi::c_int;
    pub fn mqueue_open(
        name: *const core::ffi::c_char, maxmsg: core::ffi::c_int, msgsize: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn mqueue_send(
        idx: core::ffi::c_int, buf: *const core::ffi::c_void, len: core::ffi::c_ulong, prio: core::ffi::c_uint,
    ) -> core::ffi::c_long;
    pub fn mqueue_receive(
        idx: core::ffi::c_int, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong, prio_out: *mut core::ffi::c_uint,
    ) -> core::ffi::c_long;
    pub fn mqueue_getattr(
        idx: core::ffi::c_int, flags: *mut core::ffi::c_long, maxmsg: *mut core::ffi::c_long,
        msgsize: *mut core::ffi::c_long, curmsgs: *mut core::ffi::c_long,
    ) -> core::ffi::c_int;
    pub fn mqueue_setattr(
        idx: core::ffi::c_int, new_flags: core::ffi::c_long, old_flags_out: *mut core::ffi::c_long,
    ) -> core::ffi::c_int;
    pub fn mqueue_unlink(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn net_settings() -> net_settings_t;
    pub fn net_dhcp() -> core::ffi::c_int;
    pub fn net_demo();
    pub fn net_rx_service();
    pub fn netcon_task();
    pub fn net_ping_gateway() -> core::ffi::c_int;
    pub fn net_ping_host(host: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn dns_resolve(host: *const core::ffi::c_char, out_ip: *mut u8) -> core::ffi::c_int;
    pub fn parse_ipv4(s: *const core::ffi::c_char, out: *mut u8) -> core::ffi::c_int;
    pub fn net_sntp() -> core::ffi::c_int;
    pub fn net_tftp_get(filename: *const core::ffi::c_char, out: *mut core::ffi::c_void, max: u32)
    -> core::ffi::c_long;
    pub fn http_get(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn http_get_sse(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn http_post(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, ctype: *const core::ffi::c_char,
        body: *const core::ffi::c_char, bodylen: core::ffi::c_int, out: *mut core::ffi::c_char, max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn ws_open(url: *const core::ffi::c_char, status: *mut core::ffi::c_int) -> core::ffi::c_int;
    pub fn ws_exchange(
        id: core::ffi::c_int, sendbuf: *const core::ffi::c_char, sendtot: core::ffi::c_int,
        out: *mut core::ffi::c_char, outmax: core::ffi::c_int, nrecv: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn ws_serve(
        port: u16, lastmsg: *mut core::ffi::c_char, lastmax: core::ffi::c_int, nframes: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn tcp_connect(c: *mut tcp_conn, ip: *const u8, port: u16) -> core::ffi::c_int;
    pub fn tcp_write(c: *mut tcp_conn, data: *const u8, len: core::ffi::c_int) -> core::ffi::c_int;
    pub fn tcp_read(c: *mut tcp_conn, out: *mut u8, max: core::ffi::c_int, ticks: u64) -> core::ffi::c_int;
    pub fn tcp_close(c: *mut tcp_conn);
    pub fn net_tcp_serve(
        port: u16, resp: *const u8, resp_len: core::ffi::c_int, reqbuf: *mut u8, reqmax: core::ffi::c_int,
        timeout_ticks: u64,
    ) -> core::ffi::c_int;
    pub fn net_tcp_accept(port: u16, reqbuf: *mut u8, reqmax: core::ffi::c_int, timeout_ticks: u64)
    -> core::ffi::c_int;
    pub fn net_tcp_respond(resp: *const u8, resp_len: core::ffi::c_int) -> core::ffi::c_int;
    pub fn net_udp_send(
        dstip: *const u8, dport: u16, sport: u16, payload: *const core::ffi::c_void, plen: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn net_udp_recv(
        sport: u16, buf: *mut core::ffi::c_void, max: core::ffi::c_int, srcip: *mut u8, srcport: *mut u16,
        timeout_ms: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn net_raw_send(frame: *const core::ffi::c_void, len: core::ffi::c_int) -> core::ffi::c_int;
    pub fn net_raw_recv(
        buf: *mut core::ffi::c_void, max: core::ffi::c_int, timeout_ms: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn cookie_header_for(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, secure: core::ffi::c_int,
        out: *mut core::ffi::c_char, max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn cookie_harvest_from(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, resp: *const core::ffi::c_char,
        len: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn nic_init() -> core::ffi::c_int;
    pub fn nic_name() -> *const core::ffi::c_char;
    pub fn e1000_report();
    pub fn nvgpu_drm_ok() -> core::ffi::c_int;
    pub fn nvgpu_pci_bdf(bus: *mut core::ffi::c_uint, slot: *mut core::ffi::c_uint, func: *mut core::ffi::c_uint);
    pub fn nvgpu_pci_cfg(off: core::ffi::c_uint) -> u32;
    pub fn nvme_init() -> core::ffi::c_int;
    pub fn nvme_selftest();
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
    pub fn pci_enable_bus_master(d: *const pci_device_t);
    pub fn pci_enumerate();
    pub fn pci_collect(out: *mut pci_device_t, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn pci_selftest();
    pub fn pic_mask(line: u8);
    pub fn pic_unmask(line: u8);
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
    pub fn pty_open() -> core::ffi::c_int;
    pub fn pty_read(id: core::ffi::c_int, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn pty_write(id: core::ffi::c_int, buf: *const core::ffi::c_void, len: core::ffi::c_ulong)
    -> core::ffi::c_long;
    pub fn pty_close(id: core::ffi::c_int) -> core::ffi::c_int;
    pub fn pty_ctl(id: core::ffi::c_int, cmd: core::ffi::c_int, arg: core::ffi::c_int) -> core::ffi::c_int;
    pub fn pty_release_pid(pid: core::ffi::c_int);
    pub fn random_init();
    pub fn random_bytes(buf: *mut core::ffi::c_void, len: usize) -> core::ffi::c_int;
    pub fn rtc_now(t: *mut rtc_time);
    pub fn rtc_set(t: *const rtc_time);
    pub fn rtc_unix() -> u32;
    pub fn rtc_selftest();
    pub fn syscall_dispatch(regs: *mut registers);
    pub fn sem_named_open(
        name: *const core::ffi::c_char, oflag: core::ffi::c_int, value: core::ffi::c_uint,
    ) -> core::ffi::c_int;
    pub fn sem_named_close(idx: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sem_named_unlink(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn sem_named_wait(idx: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sem_named_trywait(idx: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sem_named_post(idx: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sem_named_getvalue(idx: core::ffi::c_int, out: *mut core::ffi::c_int) -> core::ffi::c_int;
    pub fn serial_enable_rx_irq();
    pub fn shm_unlink(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn shm_max_bytes() -> u64;
    pub fn shm_selftest();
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
    pub fn strcmp(a: *const core::ffi::c_char, b: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn swap_out(phys: u64) -> core::ffi::c_int;
    pub fn sysv_semget(key: core::ffi::c_int, nsems: core::ffi::c_int, flags: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sysv_semop(id: core::ffi::c_int, sops: *mut sembuf, nsops: core::ffi::c_uint) -> core::ffi::c_int;
    pub fn sysv_semctl(
        id: core::ffi::c_int, semnum: core::ffi::c_int, cmd: core::ffi::c_int, arg: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn sysv_msgget(key: core::ffi::c_int, flags: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sysv_msgsnd(
        id: core::ffi::c_int, mtype: core::ffi::c_long, data: *const core::ffi::c_void, len: core::ffi::c_int,
        flags: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn sysv_msgrcv(
        id: core::ffi::c_int, mtyp: core::ffi::c_long, out: *mut core::ffi::c_void, max: core::ffi::c_int,
        mtype_out: *mut core::ffi::c_long, flags: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn sysv_msgctl(id: core::ffi::c_int, cmd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sysv_shmget(key: core::ffi::c_int, size: u64, flags: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sysv_shmat(id: core::ffi::c_int) -> u64;
    pub fn sysv_shmctl(id: core::ffi::c_int, cmd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn sched_init();
    pub fn task_create(
        entry: ::core::option::Option<unsafe extern "C" fn()>, cr3: u64, proc_: *mut core::ffi::c_void,
    ) -> *mut task_t;
    pub fn task_create_stack(
        entry: ::core::option::Option<unsafe extern "C" fn()>, cr3: u64, proc_: *mut core::ffi::c_void,
        stack_size: core::ffi::c_int,
    ) -> *mut task_t;
    pub fn schedule();
    pub fn task_yield();
    pub fn task_exit();
    pub fn task_current_id() -> core::ffi::c_int;
    pub fn task_self() -> *mut task_t;
    pub fn task_set_fs_base(b: u64);
    pub fn task_fs_base() -> u64;
    pub fn task_set_robust(r: u64);
    pub fn task_robust() -> u64;
    pub fn task_block();
    pub fn task_block_timeout(deadline_ms: u64);
    pub fn task_sleep_ms(ms: u64);
    pub fn task_stack_low_water(who: *mut *const core::ffi::c_char, total: *mut u64) -> u64;
    pub fn task_set_name(n: *const core::ffi::c_char);
    pub fn task_name_of(t: *mut task_t) -> *const core::ffi::c_char;
    pub fn task_fs_base_selftest();
    pub fn task_fs_base_live(live: *mut u64, cached: *mut u64, core: *mut core::ffi::c_int);
    pub fn task_fs_base_last(tid: *mut core::ffi::c_int, seq: *mut u64, now: *mut u64);
    pub fn task_fs_base_stamp(seq: *mut u64, core: *mut core::ffi::c_int);
    pub fn task_kernel_enter();
    pub fn task_kernel_leave();
    pub fn task_count() -> core::ffi::c_int;
    pub fn sched_selftest();
    pub fn fpu_xsave_arm();
    pub fn task_snapshot(out: *mut task_info_t, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn idle_hlt();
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
    pub fn lock_selftest();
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
    pub fn tls_get(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, out: *mut u8, max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn tls_ws_open(host: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn tls_ws_write(data: *const u8, len: core::ffi::c_int) -> core::ffi::c_int;
    pub fn tls_ws_read(out: *mut u8, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn tls_ws_close();
    pub fn tls_cert_status() -> core::ffi::c_int;
    pub fn tls_chain_anchored() -> core::ffi::c_int;
    pub fn tls_host_match() -> core::ffi::c_int;
    pub fn tls_leaf_cn() -> *const core::ffi::c_char;
    pub fn tls_leaf_expiry() -> *const core::ffi::c_char;
    pub static mut g_unix_verbose: core::ffi::c_int;
    pub fn unix_listen(path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn unix_connect(path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn unix_accept(lid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_send(ep: core::ffi::c_int, buf: *const core::ffi::c_void, len: core::ffi::c_ulong)
    -> core::ffi::c_long;
    pub fn unix_recv(ep: core::ffi::c_int, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn unix_close(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_wait_any(eps: *const core::ffi::c_int, n: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_socketpair(a: *mut core::ffi::c_int, b: *mut core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_readable(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_peer_pid(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_send_ex(
        ep: core::ffi::c_int, buf: *const core::ffi::c_void, len: core::ffi::c_ulong, nb: core::ffi::c_int,
    ) -> core::ffi::c_long;
    pub fn unix_pending(lid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_accept_nb(lid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_unlisten(lid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_shutdown(ep: core::ffi::c_int, how: core::ffi::c_int) -> core::ffi::c_int;
    pub fn usb_tablet_init() -> core::ffi::c_int;
    pub fn usb_tablet_poll();
    pub fn usb_kbd_init() -> core::ffi::c_int;
    pub fn usb_kbd_poll();
    pub fn usb_kbd_selftest();
    pub fn usb_storage_init() -> core::ffi::c_int;
    pub fn usb_storage_selftest();
    pub fn vdso_init();
    pub fn vdso_tick(ticks: u64);
    pub fn vdso_set_realtime(unix_sec: u64);
    pub fn vfs_pread(
        name: *const core::ffi::c_char, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong, off: u64,
    ) -> core::ffi::c_long;
    pub fn vfs_pwrite(
        name: *const core::ffi::c_char, buf: *const core::ffi::c_void, len: core::ffi::c_ulong, off: u64,
    ) -> core::ffi::c_long;
    pub fn vfs_overlay_mount(lower: *const core::ffi::c_char, upper: *const core::ffi::c_char);
    pub fn vfs_list(out: *mut vfs_dirent, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn vfs_list_path(
        path: *const core::ffi::c_char, out: *mut vfs_dirent, max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn vfs_read(
        name: *const core::ffi::c_char, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn vfs_write(
        name: *const core::ffi::c_char, buf: *const core::ffi::c_void, len: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn vfs_remove(name: *const core::ffi::c_char) -> core::ffi::c_long;
    pub fn vfs_mkdir(path: *const core::ffi::c_char) -> core::ffi::c_long;
    pub fn vfs_symlink(linkpath: *const core::ffi::c_char, target: *const core::ffi::c_char) -> core::ffi::c_long;
    pub fn vfs_readlink(
        path: *const core::ffi::c_char, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn vfs_link(oldpath: *const core::ffi::c_char, newpath: *const core::ffi::c_char) -> core::ffi::c_long;
    pub fn vfs_rename_path(oldpath: *const core::ffi::c_char, newpath: *const core::ffi::c_char) -> core::ffi::c_long;
    pub fn vfs_rename2(
        oldpath: *const core::ffi::c_char, newpath: *const core::ffi::c_char, flags: core::ffi::c_int,
    ) -> core::ffi::c_long;
    pub fn vfs_truncate(path: *const core::ffi::c_char, newlen: u64) -> core::ffi::c_long;
    pub fn vfs_utimes(
        path: *const core::ffi::c_char, atime: core::ffi::c_long, mtime: core::ffi::c_long,
    ) -> core::ffi::c_long;
    pub fn vfs_chmod(path: *const core::ffi::c_char, mode: u32) -> core::ffi::c_long;
    pub fn vfs_chown(
        path: *const core::ffi::c_char, uid: core::ffi::c_long, gid: core::ffi::c_long,
    ) -> core::ffi::c_long;
    pub fn vfs_stat(path: *const core::ffi::c_char, st: *mut statx) -> core::ffi::c_int;
    pub fn vfs_lstat(path: *const core::ffi::c_char, st: *mut statx) -> core::ffi::c_int;
    pub fn vfs_fiemap(
        path: *const core::ffi::c_char, out: *mut ext2_extent_t, max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn vfs_punch_hole(path: *const core::ffi::c_char, offset: u64, len: u64) -> core::ffi::c_long;
    pub fn vfs_setxattr(
        path: *const core::ffi::c_char, name: *const core::ffi::c_char, val: *const core::ffi::c_void,
        vlen: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn vfs_getxattr(
        path: *const core::ffi::c_char, name: *const core::ffi::c_char, out: *mut core::ffi::c_void,
        max: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn vfs_listxattr(
        path: *const core::ffi::c_char, out: *mut core::ffi::c_char, max: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn vfs_removexattr(path: *const core::ffi::c_char, name: *const core::ffi::c_char) -> core::ffi::c_long;
    pub fn vfs_bind(from: *const core::ffi::c_char, to: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn vfs_unshare() -> core::ffi::c_int;
    pub fn vfs_ready(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn vfs_chdir(path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn vfs_tree(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_long;
    pub fn vfs_df(freeb: *mut u64, totalb: *mut u64);
    pub fn vfs_find(
        want: *const core::ffi::c_char, out: *mut core::ffi::c_char, max: core::ffi::c_int,
    ) -> core::ffi::c_long;
    pub fn vfs_rename(path: *const core::ffi::c_char, newname: *const core::ffi::c_char) -> core::ffi::c_long;
    pub fn vfs_drop_caches_for(abs: *const core::ffi::c_char);
    pub fn files_selftest();
    pub fn virtio_blk_init() -> core::ffi::c_int;
    pub fn virtio_blk_selftest();
    pub fn virtio_console_init() -> core::ffi::c_int;
    pub fn virtio_console_selftest();
    pub fn virtio_gpu_has_3d() -> core::ffi::c_int;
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
    pub fn vmm_protect(virt: u64, flags: u64) -> core::ffi::c_int;
    pub fn vmm_harden_kernel();
    pub fn kstack_alloc(size: u64) -> *mut core::ffi::c_void;
    pub fn kstack_free(stackbase: *mut core::ffi::c_void, size: u64);
    pub fn kstack_selftest();
    pub fn vmm_hhdm_selftest();
    pub fn vmm_user_ok(ptr: u64, len: u64) -> core::ffi::c_int;
    pub fn vmm_user_str_ok(ptr: u64, max: u64) -> core::ffi::c_int;
    pub fn vmm_wss(cr3: u64, out: *mut vmm_wss_t);
    pub fn vmm_invlpg_one(virt: u64);
    pub fn vmm_pte_raw(virt: u64) -> u64;
    pub fn vmm_set_raw(virt: u64, pte: u64);
    pub fn vmm_tlb_shootdown() -> core::ffi::c_int;
    pub fn vmm_tlb_discharge();
    pub fn vmm_tlb_shootdown_count() -> core::ffi::c_ulong;
    pub fn vmm_tlb_selftest() -> core::ffi::c_int;
    pub fn xhci_init() -> core::ffi::c_int;
    pub fn xhci_selftest();
    pub fn cpu_harden_ap();
    pub fn drm_is_node_path(path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn drm_open_node() -> core::ffi::c_int;
    pub fn drm_close_node(id: core::ffi::c_int);
    pub fn drm_map_frame_ref(node: core::ffi::c_int, off: u64, page: u64) -> u64;
    pub fn drm_map_size(node: core::ffi::c_int, off: u64) -> u64;
    pub fn app_drm_prime_fd(bo_handle: u32) -> core::ffi::c_int;
    pub fn app_drm_prime_handle_of(fd: core::ffi::c_int) -> core::ffi::c_int;
}
