mod types;
pub use types::*;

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
        data: *const u8, len: core::ffi::c_int, ow: *mut core::ffi::c_int, oh: *mut core::ffi::c_int,
    ) -> *mut u8;
    pub fn decode_svg(
        data: *const u8, len: core::ffi::c_int, ow: *mut core::ffi::c_int, oh: *mut core::ffi::c_int,
    ) -> *mut u8;
    pub fn png_encode(
        rgb: *const u8, w: core::ffi::c_int, h: core::ffi::c_int, out: *mut u8, outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn inflate(
        src: *const u8, srclen: core::ffi::c_int, dst: *mut u8, dstcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn raw_deflate(
        src: *const u8, len: core::ffi::c_int, out: *mut u8, outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn gz_inflate(gz: *const u8, len: core::ffi::c_int, dst: *mut u8, dstcap: core::ffi::c_int)
    -> core::ffi::c_int;
    pub fn gz_deflate(
        src: *const u8, len: core::ffi::c_int, out: *mut u8, outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn js_run(
        source: *const core::ffi::c_char, out: *mut core::ffi::c_char, max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn dns_resolve(host: *const core::ffi::c_char, out_ip: *mut u8) -> core::ffi::c_int;
    pub fn parse_ipv4(s: *const core::ffi::c_char, out: *mut u8) -> core::ffi::c_int;
    pub fn http_get(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn http_get_sse(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn ws_open(url: *const core::ffi::c_char, status: *mut core::ffi::c_int) -> core::ffi::c_int;
    pub fn ws_exchange(
        id: core::ffi::c_int, sendbuf: *const core::ffi::c_char, sendtot: core::ffi::c_int,
        out: *mut core::ffi::c_char, outmax: core::ffi::c_int, nrecv: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn http_post(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, ctype: *const core::ffi::c_char,
        body: *const core::ffi::c_char, bodylen: core::ffi::c_int, out: *mut core::ffi::c_char, max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn tcp_connect(c: *mut tcp_conn, ip: *const u8, port: u16) -> core::ffi::c_int;
    pub fn tcp_write(c: *mut tcp_conn, data: *const u8, len: core::ffi::c_int) -> core::ffi::c_int;
    pub fn tcp_read(c: *mut tcp_conn, out: *mut u8, max: core::ffi::c_int, ticks: u64) -> core::ffi::c_int;
    pub fn tcp_close(c: *mut tcp_conn);
    pub fn cookie_header_for(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, secure: core::ffi::c_int,
        out: *mut core::ffi::c_char, max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn cookie_harvest_from(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, resp: *const core::ffi::c_char,
        len: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn random_bytes(buf: *mut core::ffi::c_void, len: usize) -> core::ffi::c_int;
    pub fn rtc_now(t: *mut rtc_time);
    pub fn sha1_hash(data: *const u8, len: usize, out: *mut u8);
    pub fn sha256(data: *const u8, len: usize, out: *mut u8);
    pub fn sha512(msg: *const u8, len: usize, out: *mut u8);
    pub fn tar_extract(
        tar: *const u8, len: core::ffi::c_int, emit: tar_emit_fn, ctx: *mut core::ffi::c_void,
    ) -> core::ffi::c_int;
    pub fn task_create_stack(
        entry: ::core::option::Option<unsafe extern "C" fn()>, cr3: u64, proc_: *mut core::ffi::c_void,
        stack_size: core::ffi::c_int,
    ) -> *mut task_t;
    pub fn timer_ticks() -> u64;
    pub fn timer_wait(ticks: u64);
    pub fn tls_get(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, out: *mut u8, max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn tls_get_sse(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, out: *mut u8, max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn tls_post(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, ctype: *const core::ffi::c_char,
        body: *const core::ffi::c_char, bodylen: core::ffi::c_int, out: *mut u8, max: core::ffi::c_int,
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
        hostport: *const core::ffi::c_char, host: *mut core::ffi::c_char, hostsz: core::ffi::c_int,
        defport: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn url_request_path(path: *const core::ffi::c_char, out: *mut core::ffi::c_char, outsz: core::ffi::c_int);
    pub fn vfs_read(
        name: *const core::ffi::c_char, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn vfs_write(
        name: *const core::ffi::c_char, buf: *const core::ffi::c_void, len: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn wav_parse(
        data: *const u8, len: core::ffi::c_int, channels: *mut core::ffi::c_int, rate: *mut core::ffi::c_int,
        bits: *mut core::ffi::c_int, pcm_off: *mut core::ffi::c_long, pcm_len: *mut core::ffi::c_long,
    ) -> core::ffi::c_int;
    pub fn zip_extract(
        zip: *const u8, ziplen: core::ffi::c_int, emit: zip_emit_fn, ctx: *mut core::ffi::c_void, scratch: *mut u8,
        scratchcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
}
