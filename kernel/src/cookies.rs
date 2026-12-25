use core::ffi::{c_char, c_int};

use capi::export;
use capi::memory::{Buffer, bytes, text};
use web::cookies::{Jar, Request};

use crate::lock::Lock;
use crate::timer;

/// HTTP and HTTPS share it, because a site may set a cookie on the way from one to the other.
static JAR: Lock<Jar> = Lock::new(Jar::new());

pub fn for_request<'a>(host: &[u8], path: &[u8], is_secure: bool, out: &'a mut [u8]) -> &'a [u8] {
    let request = Request { host, path, secure: is_secure, from_script: false, now_ms: timer::ms() };
    let len = JAR.lock().header(&request, out);
    &out[..len]
}

pub fn keep(host: &[u8], path: &[u8], response: &[u8]) -> usize {
    JAR.lock().keep_all(host, path, response, timer::ms())
}

export! {
    unsafe fn cookie_header_for(
        host: *const c_char, path: *const c_char, secure: c_int, out: *mut c_char, max: c_int,
    ) -> c_int {
        let mut out = Buffer::new(out, max);
        let len = for_request(text(host), text(path), secure != 0, out.text_mut()).len();
        out.end_at(len);
        len as c_int
    }
    unsafe fn cookie_harvest_from(host: *const c_char, path: *const c_char, resp: *const c_char, len: c_int) -> c_int {
        keep(text(host), text(path), bytes(resp, len)) as c_int
    }
}
