use core::ffi::{CStr, c_char, c_int};

use capi::export;
use capi::memory::{Buffer, bytes};
use web::cookies::{Jar, Request};

use crate::bindings::timer_ticks;
use crate::lock::Lock;

const MS_PER_TICK: u64 = 10;

/// HTTP and HTTPS share it, because a site may set a cookie on the way from one to the other.
static JAR: Lock<Jar> = Lock::new(Jar::new());

fn now_ms() -> u64 {
    // SAFETY: reads a counter.
    unsafe { timer_ticks() * MS_PER_TICK }
}

fn header(request: &Request, mut out: Buffer) -> c_int {
    let len = JAR.lock().header(request, out.text_mut());
    out.end_at(len);
    len as c_int
}

export! {
    unsafe fn cookie_header_for(
        host: *const c_char, path: *const c_char, secure: c_int, out: *mut c_char, max: c_int,
    ) -> c_int {
        let (host, path) = (CStr::from_ptr(host).to_bytes(), CStr::from_ptr(path).to_bytes());
        let request = Request { host, path, secure: secure != 0, from_script: false, now_ms: now_ms() };
        header(&request, Buffer::new(out, max))
    }
    unsafe fn cookie_script_view(
        host: *const c_char, path: *const c_char, secure: c_int, out: *mut c_char, max: c_int,
    ) -> c_int {
        let (host, path) = (CStr::from_ptr(host).to_bytes(), CStr::from_ptr(path).to_bytes());
        let request = Request { host, path, secure: secure != 0, from_script: true, now_ms: now_ms() };
        header(&request, Buffer::new(out, max))
    }
    unsafe fn cookie_harvest_from(host: *const c_char, path: *const c_char, resp: *const c_char, len: c_int) -> c_int {
        let (host, path) = (CStr::from_ptr(host).to_bytes(), CStr::from_ptr(path).to_bytes());
        JAR.lock().keep_all(host, path, bytes(resp, len), now_ms()) as c_int
    }
    unsafe fn cookie_set_one(host: *const c_char, path: *const c_char, hdr: *const c_char) -> c_int {
        let (host, path) = (CStr::from_ptr(host).to_bytes(), CStr::from_ptr(path).to_bytes());
        c_int::from(JAR.lock().set(host, path, CStr::from_ptr(hdr).to_bytes(), now_ms()))
    }
}

export! {
    fn cookie_reset() { JAR.lock().clear() }
}
