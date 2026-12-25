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
pub type zip_emit_fn = ::core::option::Option<
    unsafe extern "C" fn(
        ctx: *mut core::ffi::c_void,
        name: *const core::ffi::c_char,
        namelen: core::ffi::c_int,
        data: *const u8,
        datalen: core::ffi::c_int,
    ),
>;
unsafe extern "C" {
    pub fn browser_create(url: *const core::ffi::c_char) -> *mut browser_t;
    pub fn browser_poll(b: *mut browser_t);
    pub fn browser_render(b: *mut browser_t, pixels: *mut u32, w: core::ffi::c_int, h: core::ffi::c_int);
    pub fn browser_key(b: *mut browser_t, key: core::ffi::c_int);
    pub fn browser_click(b: *mut browser_t, x: core::ffi::c_int, y: core::ffi::c_int);
    pub fn chacha20_keystream(out: *mut u8, len: usize, key: *const u8, counter: u32, nonce: *const u8);
    pub fn kprintf(fmt: *const core::ffi::c_char, ...);
    pub static font_width: core::ffi::c_int;
    pub static font_height: core::ffi::c_int;
    pub static mut font_glyphs: [[core::ffi::c_uchar; 16usize]; 128usize];
    pub static mut font_ext: [[core::ffi::c_uchar; 16usize]; 128usize];
    pub fn font_cp_to_glyph(cp: core::ffi::c_ulong) -> core::ffi::c_uchar;
    pub fn decode_image(
        data: *const u8,
        len: core::ffi::c_int,
        ow: *mut core::ffi::c_int,
        oh: *mut core::ffi::c_int,
    ) -> *mut u8;
    pub fn decode_svg(
        data: *const u8,
        len: core::ffi::c_int,
        ow: *mut core::ffi::c_int,
        oh: *mut core::ffi::c_int,
    ) -> *mut u8;
    pub fn png_encode(
        rgb: *const u8,
        w: core::ffi::c_int,
        h: core::ffi::c_int,
        out: *mut u8,
        outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn inflate(
        src: *const u8,
        srclen: core::ffi::c_int,
        dst: *mut u8,
        dstcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn raw_deflate(
        src: *const u8,
        len: core::ffi::c_int,
        out: *mut u8,
        outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn gz_inflate(gz: *const u8, len: core::ffi::c_int, dst: *mut u8, dstcap: core::ffi::c_int)
    -> core::ffi::c_int;
    pub fn gz_deflate(
        src: *const u8,
        len: core::ffi::c_int,
        out: *mut u8,
        outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn js_run(
        source: *const core::ffi::c_char,
        out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn dns_resolve(host: *const core::ffi::c_char, out_ip: *mut u8) -> core::ffi::c_int;
    pub fn parse_ipv4(s: *const core::ffi::c_char, out: *mut u8) -> core::ffi::c_int;
    pub fn http_get(
        host: *const core::ffi::c_char,
        path: *const core::ffi::c_char,
        out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn http_get_sse(
        host: *const core::ffi::c_char,
        path: *const core::ffi::c_char,
        out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn ws_open(url: *const core::ffi::c_char, status: *mut core::ffi::c_int) -> core::ffi::c_int;
    pub fn ws_exchange(
        id: core::ffi::c_int,
        sendbuf: *const core::ffi::c_char,
        sendtot: core::ffi::c_int,
        out: *mut core::ffi::c_char,
        outmax: core::ffi::c_int,
        nrecv: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn http_post(
        host: *const core::ffi::c_char,
        path: *const core::ffi::c_char,
        ctype: *const core::ffi::c_char,
        body: *const core::ffi::c_char,
        bodylen: core::ffi::c_int,
        out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn tcp_connect(c: *mut tcp_conn, ip: *const u8, port: u16) -> core::ffi::c_int;
    pub fn tcp_write(c: *mut tcp_conn, data: *const u8, len: core::ffi::c_int) -> core::ffi::c_int;
    pub fn tcp_read(c: *mut tcp_conn, out: *mut u8, max: core::ffi::c_int, ticks: u64) -> core::ffi::c_int;
    pub fn tcp_close(c: *mut tcp_conn);
    pub fn cookie_header_for(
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
    pub fn random_bytes(buf: *mut core::ffi::c_void, len: usize) -> core::ffi::c_int;
    pub fn rtc_now(t: *mut rtc_time);
    pub fn sha1_hash(data: *const u8, len: usize, out: *mut u8);
    pub fn sha256(data: *const u8, len: usize, out: *mut u8);
    pub fn sha512(msg: *const u8, len: usize, out: *mut u8);
    pub fn tar_extract(
        tar: *const u8,
        len: core::ffi::c_int,
        emit: tar_emit_fn,
        ctx: *mut core::ffi::c_void,
    ) -> core::ffi::c_int;
    pub fn task_create_stack(
        entry: ::core::option::Option<unsafe extern "C" fn()>,
        cr3: u64,
        proc_: *mut core::ffi::c_void,
        stack_size: core::ffi::c_int,
    ) -> *mut task_t;
    pub fn timer_ticks() -> u64;
    pub fn timer_wait(ticks: u64);
    pub fn tls_get(
        host: *const core::ffi::c_char,
        path: *const core::ffi::c_char,
        out: *mut u8,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn tls_get_sse(
        host: *const core::ffi::c_char,
        path: *const core::ffi::c_char,
        out: *mut u8,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn tls_post(
        host: *const core::ffi::c_char,
        path: *const core::ffi::c_char,
        ctype: *const core::ffi::c_char,
        body: *const core::ffi::c_char,
        bodylen: core::ffi::c_int,
        out: *mut u8,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn tls_ws_open(host: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn tls_ws_write(data: *const u8, len: core::ffi::c_int) -> core::ffi::c_int;
    pub fn tls_ws_read(out: *mut u8, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn tls_ws_close();
    pub fn tls_fail_reason() -> *const core::ffi::c_char;
    pub fn tls_cert_status() -> core::ffi::c_int;
    pub fn tls_chain_anchored() -> core::ffi::c_int;
    pub fn tls_host_match() -> core::ffi::c_int;
    pub fn tls_leaf_cn() -> *const core::ffi::c_char;
    pub fn tls_leaf_expiry() -> *const core::ffi::c_char;
    pub fn url_host_port(
        hostport: *const core::ffi::c_char,
        host: *mut core::ffi::c_char,
        hostsz: core::ffi::c_int,
        defport: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn url_request_path(path: *const core::ffi::c_char, out: *mut core::ffi::c_char, outsz: core::ffi::c_int);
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
    pub fn wav_parse(
        data: *const u8,
        len: core::ffi::c_int,
        channels: *mut core::ffi::c_int,
        rate: *mut core::ffi::c_int,
        bits: *mut core::ffi::c_int,
        pcm_off: *mut core::ffi::c_long,
        pcm_len: *mut core::ffi::c_long,
    ) -> core::ffi::c_int;
    pub fn zip_extract(
        zip: *const u8,
        ziplen: core::ffi::c_int,
        emit: zip_emit_fn,
        ctx: *mut core::ffi::c_void,
        scratch: *mut u8,
        scratchcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
}
