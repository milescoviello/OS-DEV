use alloc::boxed::Box;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::ffi::{c_char, c_int};
use core::sync::atomic::{AtomicU8, Ordering};

use browser::{Browser, Certificate, HttpRequest, Loaded, Platform, Surface};
use js::Message;

use crate::bindings;
use crate::export;
use crate::memory::text;

const MAX_RESPONSE: usize = 1 << 20;
const MAX_RECORDS: usize = 128 << 10;
const RECORD_HEADER: usize = 5;
const TEXT_RECORD: u8 = 1;
const BINARY_RECORD: u8 = 2;
const WORKER_STACK: c_int = 256 << 10;
const IDLE_TICKS: u64 = 2;

pub struct Window(Browser<Program>);

struct Program;

struct CText(Vec<u8>);

impl CText {
    fn new(text: &[u8]) -> Self {
        Self([text, b"\0"].concat())
    }

    fn as_ptr(&self) -> *const c_char {
        self.0.as_ptr().cast()
    }
}

fn filled(room: usize, fill: impl FnOnce(*mut u8, usize) -> i64) -> Option<Vec<u8>> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(room).ok()?;
    buffer.resize(room, 0);
    let len = usize::try_from(fill(buffer.as_mut_ptr(), room)).ok()?;
    buffer.truncate(len);
    Some(buffer)
}

fn send(request: &HttpRequest) -> Option<Vec<u8>> {
    let (host, path) = (CText::new(request.host), CText::new(request.path));
    let (host, path) = (host.as_ptr(), path.as_ptr());
    filled(MAX_RESPONSE, |out, room| {
        let (bytes, chars, room) = (out, out.cast::<c_char>(), room as c_int);
        // SAFETY: the texts end in a zero byte, and `room` bytes can be written at `out`.
        let len = unsafe {
            let seed = bindings::timer_ticks() as u32;
            match (&request.post, request.is_secure) {
                (Some(post), is_secure) => {
                    let (kind, body) = (CText::new(post.content_type), CText::new(post.body));
                    let (kind, len) = (kind.as_ptr(), post.body.len() as c_int);
                    if is_secure {
                        bindings::tls_post(host, path, kind, body.as_ptr(), len, bytes, room, seed)
                    } else {
                        bindings::http_post(host, path, kind, body.as_ptr(), len, chars, room)
                    }
                }
                (None, true) if request.is_stream => bindings::tls_get_sse(host, path, bytes, room, seed),
                (None, true) => bindings::tls_get(host, path, bytes, room, seed),
                (None, false) if request.is_stream => bindings::http_get_sse(host, path, chars, room),
                (None, false) => bindings::http_get(host, path, chars, room),
            }
        };
        len.into()
    })
}

fn to_records(messages: &[Message]) -> Vec<u8> {
    let mut records = Vec::new();
    for Message { is_binary, data } in messages {
        if records.len() + RECORD_HEADER + data.len() > MAX_RECORDS {
            break;
        }
        records.push(if *is_binary { BINARY_RECORD } else { TEXT_RECORD });
        records.extend((data.len() as u32).to_le_bytes());
        records.extend(data);
    }
    records
}

fn from_records(mut records: &[u8], count: usize) -> Vec<Message> {
    let mut messages = Vec::new();
    while messages.len() < count
        && let [kind, a, b, c, d, rest @ ..] = records
        && let Some((data, rest)) = rest.split_at_checked(u32::from_le_bytes([*a, *b, *c, *d]) as usize)
    {
        messages.push(Message { is_binary: *kind == BINARY_RECORD, data: data.to_vec() });
        records = rest;
    }
    messages
}

impl Platform for Program {
    fn read_file(&mut self, name: &[u8], most: usize) -> Option<Vec<u8>> {
        let name = CText::new(name);
        // SAFETY: the name ends in a zero byte, and `room` bytes can be written at `out`.
        filled(most, |out, room| unsafe { bindings::vfs_read(name.as_ptr(), out.cast(), room as u64) })
    }

    fn write_file(&mut self, name: &[u8], data: &[u8]) -> bool {
        let name = CText::new(name);
        // SAFETY: the name ends in a zero byte, and `data` is as long as the length passed with it.
        unsafe { bindings::vfs_write(name.as_ptr(), data.as_ptr().cast(), data.len() as u64) >= 0 }
    }

    fn hundredths(&mut self) -> u64 {
        // SAFETY: takes no arguments and only reads the clock.
        unsafe { bindings::timer_ticks() }
    }

    fn clock(&mut self) -> [i64; 6] {
        crate::js::clock()
    }

    fn random_seed(&mut self) -> u64 {
        crate::js::random_seed()
    }

    fn log(&mut self, _: &[u8]) {}

    fn request(&mut self, request: &HttpRequest) -> Option<Vec<u8>> {
        send(request)
    }

    fn connect(&mut self, url: &[u8]) -> Option<i32> {
        let mut status = 0;
        // SAFETY: the address ends in a zero byte.
        let socket = unsafe { bindings::ws_open(CText::new(url).as_ptr(), &raw mut status) };
        Some(socket).filter(|&socket| socket >= 0)
    }

    fn exchange(&mut self, socket: i32, sent: &[Message]) -> Option<Vec<Message>> {
        let sent = to_records(sent);
        let mut count = 0;
        let received = filled(MAX_RECORDS, |out, room| {
            let (records, len) = (sent.as_ptr().cast(), sent.len() as c_int);
            // SAFETY: both buffers are as long as the sizes passed with them.
            unsafe { bindings::ws_exchange(socket, records, len, out.cast(), room as c_int, &raw mut count) }.into()
        })?;
        Some(from_records(&received, usize::try_from(count).unwrap_or(0)))
    }
}

const IDLE: u8 = 0;
const WANTED: u8 = 1;
const DONE: u8 = 2;

struct Worker {
    state: AtomicU8,
    url: UnsafeCell<Vec<u8>>,
    loaded: UnsafeCell<Option<Loaded>>,
}

// SAFETY: the state says which side uses the cells: the worker while it is `WANTED`, the window otherwise.
unsafe impl Sync for Worker {}

static WORKER: Worker =
    Worker { state: AtomicU8::new(IDLE), url: UnsafeCell::new(Vec::new()), loaded: UnsafeCell::new(None) };

fn certificate() -> Certificate {
    // SAFETY: the functions return C strings that stay until the next connection, and this thread opens it.
    unsafe {
        Certificate {
            name: text(bindings::tls_leaf_cn()).to_vec(),
            expiry: text(bindings::tls_leaf_expiry()).to_vec(),
            is_anchored: bindings::tls_chain_anchored() != 0,
            is_checked: bindings::tls_cert_status() == 0,
            fits_host: bindings::tls_host_match() == 1,
        }
    }
}

extern "C" fn work() {
    loop {
        if WORKER.state.load(Ordering::Acquire) != WANTED {
            // SAFETY: takes a plain number.
            unsafe { bindings::timer_wait(IDLE_TICKS) };
            continue;
        }
        // SAFETY: the state is `WANTED`.
        let url = core::mem::take(unsafe { &mut *WORKER.url.get() });
        let mut security = None;
        let mut loaded = browser::load(
            &mut |request| {
                let response = send(request);
                if request.is_secure && security.is_none() {
                    security = Some(certificate());
                }
                response
            },
            &url,
        );
        loaded.certificate = security;
        // SAFETY: as in `certificate`.
        loaded.failure = unsafe { text(bindings::tls_fail_reason()) }.to_vec();
        // SAFETY: the state is still `WANTED`.
        unsafe { *WORKER.loaded.get() = Some(loaded) };
        WORKER.state.store(DONE, Ordering::Release);
    }
}

impl Window {
    fn load(&mut self) {
        if WORKER.state.load(Ordering::Acquire) == DONE {
            // SAFETY: the state is `DONE`.
            let loaded = unsafe { &mut *WORKER.loaded.get() }.take();
            WORKER.state.store(IDLE, Ordering::Release);
            if let Some(loaded) = loaded {
                self.0.deliver(loaded);
            }
        }
        if WORKER.state.load(Ordering::Acquire) == IDLE
            && let Some(url) = self.0.take_wanted()
        {
            // SAFETY: the state is `IDLE`.
            unsafe { *WORKER.url.get() = url };
            WORKER.state.store(WANTED, Ordering::Release);
        }
    }
}

export! {
    unsafe fn browser_create(url: *const c_char) -> *mut bindings::browser_t {
        let url = if url.is_null() { b"" } else { text(url) };
        bindings::task_create_stack(Some(work), 0, core::ptr::null_mut(), WORKER_STACK);
        Box::into_raw(Box::new(Window(Browser::new(Program, url)))).cast()
    }
    unsafe fn browser_poll(b: *mut bindings::browser_t) {
        let window = &mut *b.cast::<Window>();
        window.load();
        window.0.poll();
    }
    unsafe fn browser_render(b: *mut bindings::browser_t, pixels: *mut u32, w: c_int, h: c_int) {
        let (width, height) = (w.max(0) as usize, h.max(0) as usize);
        let pixels = core::slice::from_raw_parts_mut(pixels, width * height);
        (*b.cast::<Window>()).0.render(&mut Surface::new(pixels, width));
    }
    unsafe fn browser_key(b: *mut bindings::browser_t, key: c_int) {
        if let Ok(key) = u8::try_from(key) {
            (*b.cast::<Window>()).0.key(key);
        }
    }
    unsafe fn browser_click(b: *mut bindings::browser_t, x: c_int, y: c_int) {
        (*b.cast::<Window>()).0.click(x, y);
    }
}
