use alloc::vec::Vec;
use core::ptr;

use crate::calls::call;
use abi::*;

pub use abi::{
    ARGUMENT_SEPARATOR, AT_FDCWD, CLD_EXITED, CLOCK_MONOTONIC, CLOCK_REALTIME, DT_DIR, DT_REG, ECONNREFUSED,
    EFD_NONBLOCK, EFD_SEMAPHORE, EPOLL_CTL_ADD, EPOLL_CTL_DEL, EPOLL_CTL_MOD, EPOLLET, ETIMEDOUT, F_DUPFD, F_GETFD,
    F_GETLK, F_OK, F_SEAL_GROW, F_SEAL_SEAL, F_SEAL_SHRINK, F_SEAL_WRITE, F_SETFD, F_SETLK, F_SETLKW, F_UNLCK, F_WRLCK,
    FALLOC_FL_KEEP_SIZE, FALLOC_FL_PUNCH_HOLE, FD_CLOEXEC, FIEMAP_EXTENT_LAST, GETVAL, ICANON, IPC_CREAT, IPC_NOWAIT,
    IPC_PRIVATE, IPC_RMID, IPPROTO_TCP, LOCK_EX, LOCK_NB, LOCK_UN, MCL_CURRENT, MCL_FUTURE, MFD_ALLOW_SEALING,
    MREMAP_MAYMOVE, O_APPEND, O_CLOEXEC, O_CREAT, O_RDONLY, O_TRUNC, O_WRONLY, P_PID, POLLIN, POLLNVAL, POLLOUT,
    PR_GET_NAME, PR_SET_NAME, PR_SET_PDEATHSIG, PRIO_PROCESS, R_OK, RLIMIT_AS, RLIMIT_CORE, RLIMIT_CPU, RLIMIT_DATA,
    RLIMIT_FSIZE, RLIMIT_MEMLOCK, RLIMIT_NOFILE, RLIMIT_NPROC, RUSAGE_SELF, SA_ONSTACK, SA_SIGINFO, SCHED_FIFO,
    SCHED_OTHER, SCHED_RR, SECCOMP_RET_ALLOW, SECCOMP_RET_DENY, SECCOMP_RET_KILL, SEEK_CUR, SEEK_DATA, SEEK_END,
    SEEK_HOLE, SEEK_SET, SETVAL, SI_QUEUE, SI_TIMER, SIG_BLOCK, SIG_UNBLOCK, SIGCHLD, SIGCONT, SIGRTMIN, SIGSTOP,
    SIGTRAP, SIGTSTP, SIGUSR1, SIGWINCH, SIGXCPU, SIGXFSZ, SO_ERROR, SO_RCVTIMEO, SO_REUSEADDR, SOL_SOCKET, TCIFLUSH,
    TCIOFLUSH, TCOFLUSH, TCP_NODELAY, TIMER_ABSTIME, UTIME_NOW, UTIME_OMIT, WEXITED, WNOHANG, X_OK, epoll_event,
    fd_set, fiemap_extent, flock, mq_attr, pollfd, rlimit, rusage, sembuf, siginfo, statvfs, statx, termios, timeval,
    tms, utsname,
};

pub const CALL_TO_WRITE_A_FILE: u32 = SYS_writefile;
pub const CALL_FOR_PROCESS_ID: u32 = SYS_getpid;
const LONGEST_SHORT_NAME: usize = 255;
const MOST_NAMES: usize = 3;

pub struct Words {
    values: [u64; 6],
    used: usize,
    names: [[u8; LONGEST_SHORT_NAME + 1]; MOST_NAMES],
    long_names: [Vec<u8>; MOST_NAMES],
    used_names: usize,
    is_out_of_memory: bool,
}

impl Words {
    const fn new() -> Self {
        Self {
            values: [0; 6],
            used: 0,
            names: [[0; LONGEST_SHORT_NAME + 1]; MOST_NAMES],
            long_names: [const { Vec::new() }; MOST_NAMES],
            used_names: 0,
            is_out_of_memory: false,
        }
    }

    fn add(&mut self, value: u64) {
        self.values[self.used] = value;
        self.used += 1;
    }
}

pub trait Argument {
    fn add_to(self, words: &mut Words);
}

/// # Safety
/// Every pattern of bits is a valid value.
pub unsafe trait Plain: Sized {
    fn empty() -> Self {
        // SAFETY: zeros are valid, like every other pattern.
        unsafe { core::mem::zeroed() }
    }
}

macro_rules! plain {
    ($($ty:ty),*) => {$(
        // SAFETY: it consists of numbers.
        unsafe impl Plain for $ty {}
    )*};
}

plain!(
    u8,
    u16,
    u32,
    u64,
    i32,
    i64,
    epoll_event,
    fd_set,
    flock,
    mq_attr,
    pollfd,
    rlimit,
    rusage,
    sembuf,
    siginfo,
    statvfs,
    statx,
    timeval,
    tms,
    utsname,
    fiemap_extent,
    termios
);

// SAFETY: as for the elements.
unsafe impl<T: Plain, const LEN: usize> Plain for [T; LEN] {}

macro_rules! numbers {
    ($($ty:ty),*) => {$(
        impl Argument for $ty {
            fn add_to(self, words: &mut Words) {
                words.add(i64::from(self).cast_unsigned());
            }
        }
    )*};
}

numbers!(i32, u32, i64);

impl Argument for u64 {
    fn add_to(self, words: &mut Words) {
        words.add(self);
    }
}

impl Argument for usize {
    fn add_to(self, words: &mut Words) {
        words.add(self as u64);
    }
}

impl Argument for &[u8] {
    fn add_to(self, words: &mut Words) {
        words.add(self.as_ptr().addr() as u64);
        words.add(self.len() as u64);
    }
}

impl Argument for &mut [u8] {
    fn add_to(self, words: &mut Words) {
        words.add(self.as_mut_ptr().expose_provenance() as u64);
        words.add(self.len() as u64);
    }
}

impl<T: Plain> Argument for &T {
    fn add_to(self, words: &mut Words) {
        words.add(core::ptr::from_ref(self).addr() as u64);
    }
}

impl<T: Plain> Argument for &mut T {
    fn add_to(self, words: &mut Words) {
        words.add(core::ptr::from_mut(self).expose_provenance() as u64);
    }
}

impl<T: Argument> Argument for Option<T> {
    fn add_to(self, words: &mut Words) {
        match self {
            Some(argument) => argument.add_to(words),
            None => words.add(0),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Name<'a>(pub &'a [u8]);

impl Argument for Name<'_> {
    fn add_to(self, words: &mut Words) {
        let at = words.used_names;
        words.used_names += 1;
        let start = if let Some(room) = words.names[at][..LONGEST_SHORT_NAME].get_mut(..self.0.len()) {
            room.copy_from_slice(self.0);
            words.names[at].as_ptr()
        } else {
            let room = &mut words.long_names[at];
            if room.try_reserve_exact(self.0.len() + 1).is_ok() {
                room.extend_from_slice(self.0);
                room.push(0);
                room.as_ptr()
            } else {
                words.is_out_of_memory = true;
                ptr::null()
            }
        };
        words.add(start.addr() as u64);
    }
}

macro_rules! calls {
    ($($name:ident $(<$len:ident>)? ($($argument:ident: $ty:ty),*) = $number:ident $(after $first:literal)?;)*) => {$(
        pub fn $name $(<const $len: usize>)? ($($argument: $ty),*) -> Option<u64> {
            #[allow(unused_mut)]
            let mut words = Words::new();
            $(words.add($first);)?
            $($argument.add_to(&mut words);)*
            if words.is_out_of_memory {
                return None;
            }
            // SAFETY: every buffer goes with its own length, everything else has a fixed size, and the kernel uses
            // them only during the call.
            u64::try_from(unsafe { call($number, words.values) }).ok()
        }
    )*};
}

calls! {
    ping_gateway() = SYS_ping;
    unshare() = SYS_unshare;
    bind(from: Name, to: Name) = SYS_bind;
    overlay(lower: Name, upper: Name) = SYS_overlay;
    chdir(path: Name) = SYS_chdir;
    delete(path: Name) = SYS_delete;
    unveil(path: Name, rights: Name) = SYS_unveil;
    serve_files() = SYS_fanotify_serve;
    wait_for_file_request(always_0: i32, name: &mut [u8]) = SYS_fanotify_wait;
    wait_for_events<LEN>(names_ending_in_0: &[u8; LEN], count: i32, ms: i64) = SYS_fswait;
    answer_file_request(content: &[u8]) = SYS_fanotify_provide;
    raise(signal: u32) = SYS_raise;
    signals_as_file(signals: u32) = SYS_signalfd;
    trace_steps(count: i32) = SYS_singlestep;
    watch_call(number: u32) = SYS_seccomp;
    wait_for_watched_call(process: u32, call: &mut [u64; 4]) = SYS_seccomp_wait;
    answer_watched_call(process: u32, is_allowed: i32, result: i64) = SYS_seccomp_reply;
    close(descriptor: i32) = SYS_fdclose;
    pipe(ends: &mut [i32; 2]) = SYS_pipe;
    alarm(ms: u64) = SYS_alarm;
    thread_id() = SYS_gettid;
    process_id() = SYS_getpid;
    set_limit(resource: u32, limit: &rlimit) = SYS_setrlimit;
    usage(who: i32, usage: &mut rusage) = SYS_getrusage;
    open_queue(name: Name, most: i32, size: i32) = SYS_mq_open;
    remove_queue(name: Name) = SYS_mq_unlink;
    send(queue: i32, message: &[u8], priority: u32) = SYS_mq_send;
    receive(queue: i32, message: &mut [u8], priority: &mut u32) = SYS_mq_receive;
    queue_settings(queue: i32, settings: &mut mq_attr) = SYS_mq_getattr;
    change_queue(queue: i32, settings: &mq_attr, before: &mut mq_attr) = SYS_mq_setattr;
    semaphore_set(key: i32, count: i32, flags: u32) = SYS_semget;
    change_semaphores<LEN>(set: i32, changes: &[sembuf; LEN], count: usize) = SYS_semop;
    control_semaphore(set: i32, index: i32, command: u32, value: i32) = SYS_semctl;
    open_semaphore(name: Name, flags: u32, value: u32) = SYS_sem_open;
    close_semaphore(semaphore: i32) = SYS_sem_close;
    remove_semaphore(name: Name) = SYS_sem_unlink;
    wait_for_semaphore(semaphore: i32) = SYS_sem_wait;
    try_semaphore(semaphore: i32) = SYS_sem_trywait;
    post_semaphore(semaphore: i32) = SYS_sem_post;
    semaphore_value(semaphore: i32, value: &mut i32) = SYS_sem_getvalue;
    message_queue(key: i32, flags: u32) = SYS_msgget;
    send_typed(queue: i32, message: &[u64; 2], text_len: usize, flags: u32) = SYS_msgsnd;
    receive_typed(queue: i32, message: &mut [u64; 2], text_room: usize, kind: i64) = SYS_msgrcv;
    remove_message_queue(queue: i32, command: u32) = SYS_msgctl;
    memory_segment(key: i32, size: usize, flags: u32) = SYS_shmget;
    remove_memory_segment(segment: i32, command: u32) = SYS_shmctl;
    read_process(process: u32, from: u64, to: &mut [u8]) = SYS_process_vm_read;
    write_process(process: u32, to: u64, from: &[u8]) = SYS_process_vm_write;
    open_process(process: u32) = SYS_pidfd_open;
    advise_process(process: i32, start: u64, len: usize, advice: u32) = SYS_process_madvise;
    socket_pair(ends: &mut [i32; 2]) = SYS_socketpair;
    listen(path: Name) = SYS_unix_listen;
    stop_listening(listener: i32) = SYS_unix_unlisten;
    connect(path: Name) = SYS_unix_connect;
    accept(listener: i32) = SYS_unix_accept;
    send_bytes(socket: i32, bytes: &[u8]) = SYS_unix_send;
    receive_bytes(socket: i32, room: &mut [u8]) = SYS_unix_recv;
    shut_down(socket: i32, direction: i32) = SYS_unix_shutdown;
    wait_for_any<LEN>(sockets: &[i32; LEN], count: usize) = SYS_unix_wait_any;
    open(path: Name, flags: u32) = SYS_open;
    open_at(directory: i32, path: Name, flags: u32) = SYS_openat;
    read(descriptor: i32, room: &mut [u8]) = SYS_fdread;
    write(descriptor: i32, bytes: &[u8]) = SYS_fdwrite;
    read_at(descriptor: i32, room: &mut [u8], at: u64) = SYS_pread;
    write_at(descriptor: i32, bytes: &[u8], at: u64) = SYS_pwrite;
    seek(descriptor: i32, to: i64, whence: u32) = SYS_lseek;
    set_len(descriptor: i32, len: i64) = SYS_ftruncate;
    save_file(descriptor: i32) = SYS_fsync;
    save_content(descriptor: i32) = SYS_fdatasync;
    save_range(descriptor: i32, start: u64, len: u64, flags: u32) = SYS_sync_file_range;
    save_all() = SYS_sync;
    duplicate(descriptor: i32) = SYS_dup;
    duplicate_to(descriptor: i32, to: i32) = SYS_dup2;
    duplicate_with(descriptor: i32, to: i32, flags: u32) = SYS_dup3;
    close_range(first: i32, last: i32, flags: u32) = SYS_close_range;
    control(descriptor: i32, command: u32, value: u64) = SYS_fcntl;
    lock_range(descriptor: i32, command: u32, range: &mut flock) = SYS_fcntl;
    lock_file(path: Name, how: u32) = SYS_flock;
    copy_file(from: Name, to: Name, most: u64) = SYS_copy_file_range;
    send_file(to: i32, from: i32, at: Option<&mut i64>, most: u64) = SYS_sendfile;
    move_bytes(from: i32, to: i32, most: u64) = SYS_splice;
    copy_bytes(from: i32, to: i32, most: u64) = SYS_tee;
    memory_file(name: Name, flags: u32) = SYS_memfd_create;
    seal_memory_file(descriptor: i32, seals: u32) = SYS_memfd_seal;
    make_directory(path: Name) = SYS_mkdir;
    directory_entries(room: &mut [u8], first: i32) = SYS_getdents64;
    set_label(path: Name, name: Name, value: &[u8]) = SYS_setxattr;
    set_file_label(descriptor: i32, name: Name, value: &[u8]) = SYS_fsetxattr;
    file_label(descriptor: i32, name: Name, room: &mut [u8]) = SYS_fgetxattr;
    file_labels(descriptor: i32, room: &mut [u8]) = SYS_flistxattr;
    remove_file_label(descriptor: i32, name: Name) = SYS_fremovexattr;
    poll<LEN>(files: &mut [pollfd; LEN], count: usize, ms: i64) = SYS_poll;
    poll_with_signals<LEN>(files: &mut [pollfd; LEN], count: usize, ms: i64, blocked: u32) = SYS_ppoll;
    select(end: i32, read: Option<&mut fd_set>, write: Option<&mut fd_set>, other: i32, time: &mut timeval) = SYS_select;
    event_list(flags: u32) = SYS_epoll_create1;
    wait_for_list<LEN>(list: i32, events: &mut [epoll_event; LEN], most: usize, ms: i64) = SYS_epoll_wait;
    wait_for_list_with_signals<LEN>(
        list: i32, events: &mut [epoll_event; LEN], most: usize, ms: i64, blocked: u32
    ) = SYS_epoll_pwait;
    timer_file() = SYS_timerfd_create;
    set_timer_file(descriptor: i32, ms: i64, then_every_ms: i64) = SYS_timerfd_settime;
    set_niceness(niceness: i32) = SYS_nice;
    allowed_processors() = SYS_sched_getaffinity;
    allow_processors(processors: u32) = SYS_sched_setaffinity;
    current_processor() = SYS_sched_getcpu;
    let_others_run() = SYS_sched_yield;
    policy() = SYS_sched_getscheduler;
    set_policy(policy: u32, priority: i32) = SYS_sched_setscheduler;
    policy_priority() = SYS_sched_getparam;
    highest_priority(policy: u32) = SYS_sched_get_priority_max;
    lowest_priority(policy: u32) = SYS_sched_get_priority_min;
    round_robin_time(seconds: &mut i64, nanoseconds: &mut i64) = SYS_sched_rr_get_interval;
    change_blocked(how: u32, signals: u32) = SYS_sigprocmask;
    wait_for_signal(blocked: u32) = SYS_sigsuspend;
    queue_signal(process: u32, signal: u32, value: u64) = SYS_sigqueue;
    pause() = SYS_pause;
    control_process(option: u32, value: u64) = SYS_prctl;
    limit_of(process: u32, resource: u32, value: u64, is_change: i32) = SYS_prlimit;
    set_group(process: u32, group: u32) = SYS_setpgid;
    signal_group(group: u32, signal: u32) = SYS_killpg;
    signal_process(process: i32, signal: u32) = SYS_pidfd_send_signal;
    new_session() = SYS_setsid;
    session_of(process: u32) = SYS_getsid;
    foreground_group() = SYS_tcgetpgrp;
    set_foreground_group(group: u32) = SYS_tcsetpgrp;
    drop_waiting_keys(queue: u32) = SYS_tcflush;
    wait_for_output() = SYS_tcdrain;
    open_terminal() = SYS_pty_open;
    read_terminal(end: i32, room: &mut [u8]) = SYS_pty_read;
    write_terminal(end: i32, bytes: &[u8]) = SYS_pty_write;
    control_terminal(end: i32, command: i32, value: i32) = SYS_pty_ctl;
    can_use(path: Name, rights: u32) = SYS_access;
    can_use_at(directory: i32, path: Name, rights: u32, flags: u32) = SYS_faccessat2;
    set_own_name(option: u32, name: Name) = SYS_prctl;
    own_name(option: u32, name: &mut [u8; 20]) = SYS_prctl;
    wait_for_end(kind: u32, id: u32, end: &mut siginfo, options: u32) = SYS_waitid;
    set_len_of(path: Name, len: i64) = SYS_truncate;
    set_times(path: Name, used: i64, changed: i64) = SYS_utimens;
    set_times_of(descriptor: i32, used: i64, changed: i64) = SYS_futimens;
    set_times_at(directory: i32, path: Name, used: i64, changed: i64) = SYS_utimensat;
    about(path: Name, about: &mut statx) = SYS_statx;
    about_at(directory: i32, path: Name, about: &mut statx, flags: u32) = SYS_fstatat;
    link(name: Name, target: Name) = SYS_symlink;
    link_at(target: Name, directory: i32, name: Name) = SYS_symlinkat;
    link_target(name: Name, room: &mut [u8]) = SYS_readlink;
    link_target_at(directory: i32, name: Name, room: &mut [u8]) = SYS_readlinkat;
    second_name_at(directory: i32, name: Name, new_directory: i32, new_name: Name) = SYS_linkat;
    delete_at(directory: i32, path: Name, flags: u32) = SYS_unlinkat;
    set_rights_at(directory: i32, path: Name, rights: u32) = SYS_fchmodat;
    set_owner_at(directory: i32, path: Name, user: u32, group: u32) = SYS_fchownat;
    current_directory(room: &mut [u8]) = SYS_getcwd;
    enter_directory(descriptor: i32) = SYS_fchdir;
    about_file_system(path: Name, about: &mut statvfs) = SYS_statfs;
    sleep(seconds: i64, nanoseconds: i64) = SYS_nanosleep;
    sleep_by_clock(clock: u32, flags: u32, seconds: i64, nanoseconds: i64) = SYS_clock_nanosleep;
    clock_step(clock: u32) = SYS_clock_getres;
    set_clock(clock: u32, seconds: i64, nanoseconds: i64) = SYS_clock_settime;
    processor_times(times: &mut tms) = SYS_times;
    about_system(about: &mut utsname) = SYS_uname;
    user() = SYS_getuid;
    effective_user() = SYS_geteuid;
    group() = SYS_getgid;
    effective_group() = SYS_getegid;
    parent_id() = SYS_getppid;
    host_name(room: &mut [u8]) = SYS_gethostname;
    set_host_name(name: &[u8]) = SYS_sethostname;
    random_bytes(room: &mut [u8]) = SYS_getentropy;
    priority(kind: u32, who: u32) = SYS_getpriority;
    set_priority(kind: u32, who: u32, priority: i32) = SYS_setpriority;
    pipe_with(ends: &mut [i32; 2], flags: u32) = SYS_pipe2;
    counter_file(start: u32, flags: u32) = SYS_eventfd;
    pass_file(socket: i32, descriptor: i32) = SYS_sendfd;
    passed_file(socket: i32) = SYS_recvfd;
    file_events() = SYS_inotify_init;
    watch_name(list: i32, name: Name, events: u32) = SYS_inotify_add_watch;
    stop_watching(list: i32, watch: i32) = SYS_inotify_rm_watch;
    spawn(program: Name) = SYS_spawn;
    first_mapping(process: u32) = SYS_aslr;
    lock_all_memory(which: u32) = SYS_mlockall;
    unlock_all_memory() = SYS_munlockall;
    remove_shared_memory(name: Name) = SYS_shm_unlink;
    about_acpi(what: u32) = SYS_acpi;
    send_frame(frame: &[u8]) = SYS_raw_send;
    receive_frame(room: &mut [u8]) = SYS_raw_recv;
    make_fifo(path: Name) = SYS_mkfifo;
    open_fifo(path: Name, is_writing: i32) = SYS_fifo_open;
    count_calls(program: &[u8]) = SYS_bpf_trace;
    calls_seen(number: u32) = SYS_bpf_map_get;
    filter_calls(program: &[u8]) = SYS_seccomp_filter;
    read_line(descriptor: i32, room: &mut [u8]) = SYS_read;
    set_interval(first: u64, then_every: u64) = SYS_setitimer;
    interval(rest: &mut u64, then_every: &mut u64) = SYS_getitimer;
    waiting_signals() = SYS_sigpending;
    signal_stack(stack: &'static mut [u8]) = SYS_sigaltstack;
    new_timer(clock: u32, signal: u32, value: u64) = SYS_timer_create;
    set_timer(timer: i32, flags: u32, ms: u64, then_every_ms: u64) = SYS_timer_settime;
    timer_rest(timer: i32) = SYS_timer_gettime;
    remove_timer(timer: i32) = SYS_timer_delete;
    high_clock(what: u32) = SYS_hpet;
    terminal_number(descriptor: i32) = SYS_ptsname;
    out_of_memory(command: u32, value: u32) = SYS_oom;
    file_of_process(process: i32, descriptor: i32, flags: u32) = SYS_pidfd_getfd;
    load_test_module() = SYS_insmod;
    load_module(path: Name) = SYS_insmod_path;
    remove_module(name: Name) = SYS_rmmod;
    socket(family: u32, kind: u32) = SYS_socket;
    use_port(socket: i32, port: u32) = SYS_sock_bind;
    connect_to(socket: i32, to: &[u8; 6]) = SYS_connect;
    own_address(socket: i32, address: &mut [u8; 6]) = SYS_getsockname;
    peer_address(socket: i32, address: &mut [u8; 6]) = SYS_getpeername;
    send_to(socket: i32, to: &[u8; 6], bytes: &[u8]) = SYS_sendto;
    receive_from(socket: i32, room: &mut [u8], sender: &mut [u8; 6]) = SYS_recvfrom;
    send_datagram(to: &[u8; 4], ports: u32, bytes: &[u8]) = SYS_udp_send;
    receive_datagram(port: u32, room: &mut [u8], sender: &mut [u8; 6]) = SYS_udp_recv;
    set_option(socket: i32, level: u32, option: u32, value: &i32, len: usize) = SYS_setsockopt;
    option(socket: i32, level: u32, option: u32, value: &mut i32, len: Option<&mut u32>) = SYS_getsockopt;
    limit(resource: u32, limit: &mut rlimit) = SYS_getrlimit;
    sha1(name: Name, room: &mut [u8]) = SYS_sha1;
    sha256(name: Name, room: &mut [u8]) = SYS_sha256;
    sha512(name: Name, room: &mut [u8]) = SYS_sha512;
    encrypt(file: Name, password: Name) = SYS_crypt;
    store_content(content: &[u8], key: &mut [u8; 32]) = SYS_cas_store;
    stored_content(key: &[u8; 32], room: &mut [u8]) = SYS_cas_fetch;
    beep(hertz: u32, ms: u32) = SYS_beep;
    network_text(room: &mut [u8]) = SYS_netinfo;
    request_address() = SYS_dhcp;
    fetch_by_tftp(file: Name, room: &mut [u8]) = SYS_tftp;
    ping_host(host: Name) = SYS_pinghost;
    address_text(host: Name, room: &mut [u8]) = SYS_resolve;
    find_files(part_of_name: Name, room: &mut [u8]) = SYS_find;
    file_tree(room: &mut [u8]) = SYS_tree after 0;
    second_name(name: Name, new_name: Name) = SYS_link;
    rename(from: Name, to: Name) = SYS_rename;
    extents_of(path: Name, extents: &mut [fiemap_extent; 16], most: u32) = SYS_fiemap;
    allocate(path: Name, mode: u32, start: u64, len: u64) = SYS_fallocate;
    label_names(path: Name, room: &mut [u8]) = SYS_listxattr;
    label(path: Name, name: Name, room: &mut [u8]) = SYS_getxattr;
    remove_label(path: Name, name: Name) = SYS_removexattr;
    fetch(host: Name, path: Name, room: &mut [u8]) = SYS_http;
    fetch_securely(host: Name, path: Name, room: &mut [u8]) = SYS_https;
    browse(address: Name) = SYS_browse;
    open_web_socket(address: Name, status: &mut i32) = SYS_ws_open;
    serve_web_socket(port: u32, last: &mut [u8], count: &mut i32) = SYS_ws_serve;
    spawn_with(program: Name, argument: Name) = SYS_spawn;
    program_names(room: &mut [u8]) = SYS_apps;
    jail(program: Name, promises: Name, paths: Name) = SYS_jail;
    run_linux(path: Name, arguments: Name) = SYS_linux_run;
    ask_to_end(task: u32) = SYS_kill;
    gzip(from: Name, to: Name) = SYS_gzip;
    gunzip(from: Name, to: Name) = SYS_gunzip;
    unpack_tar(name: Name) = SYS_untar;
    unpack_zip(name: Name) = SYS_unzip;
    stop_sound() = SYS_audiostop;
    set_clock_from_network() = SYS_sntp;
    history(room: &mut [u8]) = SYS_history after 0;
    disk_space(room: &mut [u8]) = SYS_df after 0;
    pci_devices(room: &mut [u8]) = SYS_lspci;
    disks(room: &mut [u8]) = SYS_lsblk;
    volumes(room: &mut [u8]) = SYS_mounts;
    mount_image(name: Name) = SYS_losetup;
    terminal_mode(mode: &mut termios) = SYS_tcgetattr;
    set_terminal_mode(mode: &termios) = SYS_tcsetattr;
    save_screen(name: Name) = SYS_screenshot;
    show_wallpaper(name: Name) = SYS_setwall;
    reboot() = SYS_reboot;
    power_off() = SYS_poweroff;
}

pub fn change_list(list: i32, command: u32, descriptor: i32, event: Option<&epoll_event>) -> Result<(), i64> {
    let event = event.map_or(0, |event| core::ptr::from_ref(event).addr() as u64);
    let [list, descriptor] = [list, descriptor].map(|value| i64::from(value).cast_unsigned());
    // SAFETY: the kernel reads one event.
    let answer = unsafe { call(SYS_epoll_ctl, [list, command.into(), descriptor, event, 0, 0]) };
    if answer < 0 { Err(-answer) } else { Ok(()) }
}

fn with_parts<const LEN: usize>(
    numbers: [u32; 2],
    descriptor: i32,
    parts: [iovec; LEN],
    at: Option<u64>,
) -> Option<u64> {
    let [here, at_place] = numbers;
    let descriptor = i64::from(descriptor).cast_unsigned();
    let words = [descriptor, parts.as_ptr().expose_provenance() as u64, LEN as u64, at.unwrap_or(0), 0, 0];
    // SAFETY: each part has the length of the slice it was made from, and the slices outlive the call.
    u64::try_from(unsafe { call(if at.is_some() { at_place } else { here }, words) }).ok()
}

pub fn write_parts<const LEN: usize>(descriptor: i32, parts: [&[u8]; LEN], at: Option<u64>) -> Option<u64> {
    let parts = parts.map(|part| iovec { iov_base: part.as_ptr().cast_mut().cast(), iov_len: part.len() as u64 });
    with_parts([SYS_writev, SYS_pwritev], descriptor, parts, at)
}

pub fn read_parts<const LEN: usize>(descriptor: i32, parts: [&mut [u8]; LEN], at: Option<u64>) -> Option<u64> {
    let parts = parts.map(|part| iovec { iov_base: part.as_mut_ptr().cast(), iov_len: part.len() as u64 });
    with_parts([SYS_readv, SYS_preadv], descriptor, parts, at)
}

fn trace_with(request: u32, process: u32, address: u64, value: u64) -> Option<u64> {
    // SAFETY: the callers pass an address of the other process, or room for all registers.
    u64::try_from(unsafe { call(SYS_ptrace, [request.into(), process.into(), address, value, 0, 0]) }).ok()
}

pub fn offer_to_trace() -> Option<u64> {
    trace_with(PT_TRACEME, 0, 0, 0)
}

pub fn wait_for_stop(process: u32) -> Option<u64> {
    trace_with(PT_WAIT, process, 0, 0)
}

pub fn go_on(process: u32) -> Option<u64> {
    trace_with(PT_CONT, process, 0, 0)
}

pub fn step(process: u32) -> Option<u64> {
    trace_with(PT_SINGLESTEP, process, 0, 0)
}

pub fn word_of(process: u32, address: u64) -> Option<u64> {
    trace_with(PT_PEEKDATA, process, address, 0)
}

pub fn set_word_of(process: u32, address: u64, value: u64) -> Option<u64> {
    trace_with(PT_POKEDATA, process, address, value)
}

pub type Registers = [u64; 40];

pub fn registers_of(process: u32) -> Option<Registers> {
    let mut registers = [0; 40];
    trace_with(PT_GETREGS, process, registers.as_mut_ptr().expose_provenance() as u64, 0)?;
    Some(registers)
}

pub fn set_registers_of(process: u32, registers: &Registers) -> Option<u64> {
    trace_with(PT_SETREGS, process, registers.as_ptr().addr() as u64, 0)
}
