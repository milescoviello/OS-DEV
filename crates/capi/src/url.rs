use core::ffi::{c_char, c_int};

use web::url;

use crate::export;
use crate::memory::{Buffer, text};

export! {
    unsafe fn url_host_port(hostport: *const c_char, host: *mut c_char, hostsz: c_int, defport: c_int) -> c_int {
        let (all, buffer) = (text(hostport), Buffer::new(host, hostsz));
        let (name, port) = url::host_port(all, buffer.room(), defport);
        buffer.set(name);
        port
    }

    unsafe fn url_request_path(path: *const c_char, out: *mut c_char, outsz: c_int) {
        let (path, buffer) = (text(path), Buffer::new(out, outsz));
        buffer.set(url::request_path(path));
    }
}
