use core::ffi::{c_char, c_int, c_long, c_short, c_uchar, c_uint, c_ulong, c_void};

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
    pub _resv: [u32; 4],
    pub sqe: [io_sqe; 16],
    pub cqe: [io_cqe; 16],
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct mq_attr {
    pub mq_flags: c_long,
    pub mq_maxmsg: c_long,
    pub mq_msgsize: c_long,
    pub mq_curmsgs: c_long,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct siginfo {
    pub si_signo: c_int,
    pub si_errno: c_int,
    pub si_code: c_int,
    pub si_pid: c_int,
    pub si_uid: c_int,
    pub si_status: c_int,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct epoll_event {
    pub events: c_uint,
    pub data: c_ulong,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct flock {
    pub l_type: c_short,
    pub l_whence: c_short,
    pub l_start: c_long,
    pub l_len: c_long,
    pub l_pid: c_int,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct termios {
    pub c_lflag: c_uint,
    pub c_cc: [c_uchar; 8],
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct statx {
    pub stx_mode: c_uint,
    pub stx_nlink: c_uint,
    pub stx_size: c_ulong,
    pub stx_blocks: c_ulong,
    pub stx_mtime: c_ulong,
    pub stx_ctime: c_ulong,
    pub stx_atime: c_ulong,
    pub stx_ino: c_uint,
    pub stx_blksize: c_uint,
    pub stx_rdev: c_ulong,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct rlimit {
    pub rlim_cur: c_ulong,
    pub rlim_max: c_ulong,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct sembuf {
    pub sem_num: c_short,
    pub sem_op: c_short,
    pub sem_flg: c_short,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct fiemap_extent {
    pub fe_logical: c_ulong,
    pub fe_physical: c_ulong,
    pub fe_length: c_ulong,
    pub fe_flags: c_uint,
    pub _pad: c_uint,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct ru_timeval {
    pub tv_sec: c_long,
    pub tv_usec: c_long,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct rusage {
    pub ru_utime: ru_timeval,
    pub ru_stime: ru_timeval,
    pub ru_maxrss: c_long,
    pub ru_minflt: c_long,
    pub ru_majflt: c_long,
    pub ru_nvcsw: c_long,
    pub ru_nivcsw: c_long,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct tms {
    pub tms_utime: c_long,
    pub tms_stime: c_long,
    pub tms_cutime: c_long,
    pub tms_cstime: c_long,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct statvfs {
    pub f_bsize: c_ulong,
    pub f_frsize: c_ulong,
    pub f_blocks: c_ulong,
    pub f_bfree: c_ulong,
    pub f_bavail: c_ulong,
    pub f_files: c_ulong,
    pub f_ffree: c_ulong,
    pub f_namemax: c_ulong,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct utsname {
    pub sysname: [c_char; 65],
    pub nodename: [c_char; 65],
    pub release: [c_char; 65],
    pub version: [c_char; 65],
    pub machine: [c_char; 65],
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct iovec {
    pub iov_base: *mut c_void,
    pub iov_len: c_ulong,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct fd_set {
    pub fds_bits: [c_ulong; 4],
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct timeval {
    pub tv_sec: c_long,
    pub tv_usec: c_long,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct pollfd {
    pub fd: c_int,
    pub events: c_short,
    pub revents: c_short,
}
