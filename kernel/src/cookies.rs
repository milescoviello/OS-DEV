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
