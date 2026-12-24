#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct js_host {
    pub get_title: ::core::option::Option<
        unsafe extern "C" fn(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int,
    >,
    pub set_title: ::core::option::Option<unsafe extern "C" fn(title: *const core::ffi::c_char)>,
    pub stored: ::core::option::Option<unsafe extern "C" fn(key: *const core::ffi::c_char) -> *const core::ffi::c_char>,
    pub store:
        ::core::option::Option<unsafe extern "C" fn(key: *const core::ffi::c_char, value: *const core::ffi::c_char)>,
    pub remove_stored: ::core::option::Option<unsafe extern "C" fn(key: *const core::ffi::c_char)>,
    pub clear_stored: ::core::option::Option<unsafe extern "C" fn()>,
    pub content: ::core::option::Option<
        unsafe extern "C" fn(
            id: *const core::ffi::c_char,
            out: *mut core::ffi::c_char,
            max: core::ffi::c_int,
            kind: core::ffi::c_int,
        ) -> core::ffi::c_int,
    >,
    pub content_at: ::core::option::Option<
        unsafe extern "C" fn(
            at: core::ffi::c_int,
            out: *mut core::ffi::c_char,
            max: core::ffi::c_int,
            kind: core::ffi::c_int,
        ) -> core::ffi::c_int,
    >,
    pub set_content: ::core::option::Option<
        unsafe extern "C" fn(id: *const core::ffi::c_char, value: *const core::ffi::c_char, kind: core::ffi::c_int),
    >,
    pub set_content_at: ::core::option::Option<
        unsafe extern "C" fn(at: core::ffi::c_int, value: *const core::ffi::c_char, kind: core::ffi::c_int),
    >,
    pub attribute: ::core::option::Option<
        unsafe extern "C" fn(
            id: *const core::ffi::c_char,
            name: *const core::ffi::c_char,
            out: *mut core::ffi::c_char,
            max: core::ffi::c_int,
        ) -> core::ffi::c_int,
    >,
    pub attribute_at: ::core::option::Option<
        unsafe extern "C" fn(
            at: core::ffi::c_int,
            name: *const core::ffi::c_char,
            out: *mut core::ffi::c_char,
            max: core::ffi::c_int,
        ) -> core::ffi::c_int,
    >,
    pub set_attribute: ::core::option::Option<
        unsafe extern "C" fn(
            id: *const core::ffi::c_char,
            name: *const core::ffi::c_char,
            value: *const core::ffi::c_char,
        ),
    >,
    pub set_attribute_at: ::core::option::Option<
        unsafe extern "C" fn(at: core::ffi::c_int, name: *const core::ffi::c_char, value: *const core::ffi::c_char),
    >,
    pub remove_attribute:
        ::core::option::Option<unsafe extern "C" fn(id: *const core::ffi::c_char, name: *const core::ffi::c_char)>,
    pub remove_attribute_at:
        ::core::option::Option<unsafe extern "C" fn(at: core::ffi::c_int, name: *const core::ffi::c_char)>,
    pub tag: ::core::option::Option<
        unsafe extern "C" fn(
            id: *const core::ffi::c_char,
            out: *mut core::ffi::c_char,
            max: core::ffi::c_int,
        ) -> core::ffi::c_int,
    >,
    pub tag_at: ::core::option::Option<
        unsafe extern "C" fn(
            at: core::ffi::c_int,
            out: *mut core::ffi::c_char,
            max: core::ffi::c_int,
        ) -> core::ffi::c_int,
    >,
    pub query: ::core::option::Option<
        unsafe extern "C" fn(
            selector: *const core::ffi::c_char,
            places: *mut core::ffi::c_int,
            max: core::ffi::c_int,
        ) -> core::ffi::c_int,
    >,
    pub matches: ::core::option::Option<
        unsafe extern "C" fn(id: *const core::ffi::c_char, selector: *const core::ffi::c_char) -> core::ffi::c_int,
    >,
    pub matches_at: ::core::option::Option<
        unsafe extern "C" fn(at: core::ffi::c_int, selector: *const core::ffi::c_char) -> core::ffi::c_int,
    >,
    pub closest: ::core::option::Option<
        unsafe extern "C" fn(id: *const core::ffi::c_char, selector: *const core::ffi::c_char) -> core::ffi::c_int,
    >,
    pub closest_at: ::core::option::Option<
        unsafe extern "C" fn(at: core::ffi::c_int, selector: *const core::ffi::c_char) -> core::ffi::c_int,
    >,
    pub children: ::core::option::Option<
        unsafe extern "C" fn(
            id: *const core::ffi::c_char,
            places: *mut core::ffi::c_int,
            max: core::ffi::c_int,
        ) -> core::ffi::c_int,
    >,
    pub children_at: ::core::option::Option<
        unsafe extern "C" fn(
            at: core::ffi::c_int,
            places: *mut core::ffi::c_int,
            max: core::ffi::c_int,
        ) -> core::ffi::c_int,
    >,
    pub parent: ::core::option::Option<unsafe extern "C" fn(id: *const core::ffi::c_char) -> core::ffi::c_int>,
    pub parent_at: ::core::option::Option<unsafe extern "C" fn(at: core::ffi::c_int) -> core::ffi::c_int>,
    pub sibling: ::core::option::Option<
        unsafe extern "C" fn(id: *const core::ffi::c_char, direction: core::ffi::c_int) -> core::ffi::c_int,
    >,
    pub sibling_at: ::core::option::Option<
        unsafe extern "C" fn(at: core::ffi::c_int, direction: core::ffi::c_int) -> core::ffi::c_int,
    >,
    pub draw: ::core::option::Option<
        unsafe extern "C" fn(
            canvas: *const core::ffi::c_char,
            shape: core::ffi::c_int,
            a: core::ffi::c_int,
            b: core::ffi::c_int,
            c: core::ffi::c_int,
            d: core::ffi::c_int,
            color: *const core::ffi::c_char,
            text: *const core::ffi::c_char,
            line_width: core::ffi::c_int,
        ),
    >,
    pub fetch: ::core::option::Option<
        unsafe extern "C" fn(
            url: *const core::ffi::c_char,
            method: *const core::ffi::c_char,
            content_type: *const core::ffi::c_char,
            body: *const core::ffi::c_char,
            out: *mut core::ffi::c_char,
            max: core::ffi::c_int,
            status: *mut core::ffi::c_int,
        ) -> core::ffi::c_int,
    >,
    pub events: ::core::option::Option<
        unsafe extern "C" fn(
            url: *const core::ffi::c_char,
            out: *mut core::ffi::c_char,
            max: core::ffi::c_int,
            status: *mut core::ffi::c_int,
        ) -> core::ffi::c_int,
    >,
    pub connect: ::core::option::Option<
        unsafe extern "C" fn(url: *const core::ffi::c_char, status: *mut core::ffi::c_int) -> core::ffi::c_int,
    >,
    pub exchange: ::core::option::Option<
        unsafe extern "C" fn(
            socket: core::ffi::c_int,
            sent: *const core::ffi::c_char,
            size: core::ffi::c_int,
            out: *mut core::ffi::c_char,
            max: core::ffi::c_int,
            count: *mut core::ffi::c_int,
        ) -> core::ffi::c_int,
    >,
}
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
    pub fn chacha20_keystream(out: *mut u8, len: usize, key: *const u8, counter: u32, nonce: *const u8);
    pub fn parse_color(v: *const core::ffi::c_char, vl: core::ffi::c_int) -> u32;
    pub fn kprintf(fmt: *const core::ffi::c_char, ...);
    pub fn style_prop(
        s: *const core::ffi::c_char,
        n: core::ffi::c_int,
        prop: *const core::ffi::c_char,
        plen: core::ffi::c_int,
        vs: *mut core::ffi::c_int,
        ve: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn font_cp_to_glyph(cp: core::ffi::c_ulong) -> core::ffi::c_uchar;
    pub fn find_attr(
        a: *const core::ffi::c_char,
        n: core::ffi::c_int,
        name: *const core::ffi::c_char,
        val: *mut *const core::ffi::c_char,
        vlen: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn has_attr(
        a: *const core::ffi::c_char,
        n: core::ffi::c_int,
        name: *const core::ffi::c_char,
    ) -> core::ffi::c_int;
    pub fn attr_int(
        a: *const core::ffi::c_char,
        n: core::ffi::c_int,
        name: *const core::ffi::c_char,
    ) -> core::ffi::c_int;
    pub fn find_href(
        a: *const core::ffi::c_char,
        n: core::ffi::c_int,
        val: *mut *const core::ffi::c_char,
        vlen: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn uni_to_ascii(v: core::ffi::c_uint) -> core::ffi::c_char;
    pub fn decode_utf8(
        s: *const core::ffi::c_char,
        maxlen: core::ffi::c_int,
        cp: *mut core::ffi::c_uint,
    ) -> core::ffi::c_int;
    pub fn decode_entity(
        s: *const core::ffi::c_char,
        maxlen: core::ffi::c_int,
        out: *mut core::ffi::c_char,
    ) -> core::ffi::c_int;
    pub fn http_is_chunked(raw: *const core::ffi::c_char, hdr_end: core::ffi::c_int) -> core::ffi::c_int;
    pub fn http_dechunk(
        body: *mut core::ffi::c_char,
        len: core::ffi::c_int,
        cap: core::ffi::c_uint,
    ) -> core::ffi::c_int;
    pub fn http_find_loc(
        raw: *const core::ffi::c_char,
        n: core::ffi::c_int,
        out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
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
    pub fn gif_decode_anim(
        data: *const u8,
        len: core::ffi::c_int,
        out: *mut u8,
        out_cap: core::ffi::c_int,
        w: *mut core::ffi::c_int,
        h: *mut core::ffi::c_int,
        delays_cs: *mut core::ffi::c_int,
        max_frames: core::ffi::c_int,
    ) -> core::ffi::c_int;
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
    pub fn gz_inflate(gz: *const u8, len: core::ffi::c_int, dst: *mut u8, dstcap: core::ffi::c_int)
    -> core::ffi::c_int;
    pub fn gz_deflate(
        src: *const u8,
        len: core::ffi::c_int,
        out: *mut u8,
        outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn raw_deflate(
        src: *const u8,
        len: core::ffi::c_int,
        out: *mut u8,
        outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn js_set_host(host: *const js_host, url: *const core::ffi::c_char);
    pub fn js_run(
        source: *const core::ffi::c_char,
        out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn js_page_load(
        source: *const core::ffi::c_char,
        out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
        write: ::core::option::Option<unsafe extern "C" fn(arg1: *const core::ffi::c_char)>,
    ) -> core::ffi::c_int;
    pub fn js_page_event(
        source: *const core::ffi::c_char,
        out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
        write: ::core::option::Option<unsafe extern "C" fn(arg1: *const core::ffi::c_char)>,
    ) -> core::ffi::c_int;
    pub fn js_fire_event(
        id: *const core::ffi::c_char,
        type_: *const core::ffi::c_char,
        out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
        write: ::core::option::Option<unsafe extern "C" fn(arg1: *const core::ffi::c_char)>,
    ) -> core::ffi::c_int;
    pub fn js_page_reset();
    pub fn dns_resolve(host: *const core::ffi::c_char, out_ip: *mut u8) -> core::ffi::c_int;
    pub fn parse_ipv4(s: *const core::ffi::c_char, out: *mut u8) -> core::ffi::c_int;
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
    pub fn reader_main_region(
        body: *const core::ffi::c_char,
        len: core::ffi::c_int,
        lo: *mut core::ffi::c_int,
        hi: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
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
    pub fn tls_get(
        host: *const core::ffi::c_char,
        path: *const core::ffi::c_char,
        out: *mut u8,
        max: core::ffi::c_int,
        seed: u32,
    ) -> core::ffi::c_int;
    pub fn tls_get_sse(
        host: *const core::ffi::c_char,
        path: *const core::ffi::c_char,
        out: *mut u8,
        max: core::ffi::c_int,
        seed: u32,
    ) -> core::ffi::c_int;
    pub fn tls_post(
        host: *const core::ffi::c_char,
        path: *const core::ffi::c_char,
        ctype: *const core::ffi::c_char,
        body: *const core::ffi::c_char,
        bodylen: core::ffi::c_int,
        out: *mut u8,
        max: core::ffi::c_int,
        seed: u32,
    ) -> core::ffi::c_int;
    pub fn tls_ws_open(host: *const core::ffi::c_char, seed: u32) -> core::ffi::c_int;
    pub fn tls_ws_write(data: *const u8, len: core::ffi::c_int) -> core::ffi::c_int;
    pub fn tls_ws_read(out: *mut u8, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn tls_ws_close();
    pub fn tls_fail_reason() -> *const core::ffi::c_char;
    pub fn tls_cert_status() -> core::ffi::c_int;
    pub fn tls_chain_anchored() -> core::ffi::c_int;
    pub fn tls_host_match() -> core::ffi::c_int;
    pub fn tls_leaf_cn() -> *const core::ffi::c_char;
    pub fn tls_leaf_expiry() -> *const core::ffi::c_char;
    pub fn url_split(
        url: *const core::ffi::c_char,
        host: *mut core::ffi::c_char,
        hostsz: core::ffi::c_int,
    ) -> *const core::ffi::c_char;
    pub fn url_host_port(
        hostport: *const core::ffi::c_char,
        host: *mut core::ffi::c_char,
        hostsz: core::ffi::c_int,
        defport: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn url_request_path(path: *const core::ffi::c_char, out: *mut core::ffi::c_char, outsz: core::ffi::c_int);
    pub fn resolve_img_url(
        base: *const core::ffi::c_char,
        src: *const core::ffi::c_char,
        srcl: core::ffi::c_int,
        out: *mut core::ffi::c_char,
        outsz: core::ffi::c_int,
    ) -> core::ffi::c_int;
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
