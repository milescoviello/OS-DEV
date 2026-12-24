use core::ffi::{c_char, c_int};

use web::url;

use crate::export;
use crate::memory::{Buffer, bytes, text};

export! {
    unsafe fn url_split(url: *const c_char, host: *mut c_char, hostsz: c_int) -> *const c_char {
        // SAFETY: C callers pass a C string and a buffer of `hostsz` bytes that do not overlap.
        let (all, buffer) = unsafe { (text(url), Buffer::new(host, hostsz)) };
        let (name, path) = url::split(all, buffer.room());
        buffer.set(name);
        // SAFETY: the path is a tail of `all`, so the offset stays inside the string.
        path.map_or(c"/".as_ptr(), |path| unsafe { url.add(all.len() - path.len()) })
    }

    unsafe fn url_host_port(hostport: *const c_char, host: *mut c_char, hostsz: c_int, defport: c_int) -> c_int {
        // SAFETY: C callers pass a C string and a buffer of `hostsz` bytes that do not overlap.
        let (all, buffer) = unsafe { (text(hostport), Buffer::new(host, hostsz)) };
        let (name, port) = url::host_port(all, buffer.room(), defport);
        buffer.set(name);
        port
    }

    unsafe fn url_request_path(path: *const c_char, out: *mut c_char, outsz: c_int) {
        // SAFETY: C callers pass a C string and a buffer of `outsz` bytes that do not overlap.
        let (path, buffer) = unsafe { (text(path), Buffer::new(out, outsz)) };
        buffer.set(url::request_path(path));
    }

    unsafe fn resolve_img_url(base: *const c_char, src: *const c_char, srcl: c_int, out: *mut c_char, outsz: c_int) -> c_int {
        // SAFETY: C callers pass a C string, `srcl` readable bytes and a separate buffer of `outsz` bytes.
        let (base, reference, mut buffer) = unsafe { (text(base), bytes(src, srcl), Buffer::new(out, outsz)) };
        let Some(len) = url::resolve(base, reference, buffer.text_mut()) else { return 0 };
        buffer.end_at(len);
        1
    }
}
