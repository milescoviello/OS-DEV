use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::ffi::{c_char, c_int};
use core::sync::atomic::{AtomicBool, Ordering};

use js::{Content, Drawing, Element, Engine, Host, Message, Outcome, Reply, Request};

use crate::bindings::{js_host, rtc_now, rtc_time};
use crate::export;
use crate::memory::{Buffer, text};

const MEMORY: usize = 16 << 20;
const MOST_CONTENT: usize = 4096;
const MOST_ATTRIBUTE: usize = 2048;
const MOST_TITLE: usize = 80;
const MOST_ELEMENTS: usize = 256;
const MOST_REPLY: usize = 128 << 10;
const RECORD_HEADER: usize = 5;
const TEXT_RECORD: u8 = 1;
const BINARY_RECORD: u8 = 2;

type Write = Option<unsafe extern "C" fn(*const c_char)>;

#[derive(Default)]
struct CHost {
    functions: Option<&'static js_host>,
    write: Write,
}

struct Slot(UnsafeCell<Option<Engine<CHost>>>);

// SAFETY: `with_engine` lets one caller at a time use the engine.
unsafe impl Sync for Slot {}

static ENGINE: Slot = Slot(UnsafeCell::new(None));
static IS_BUSY: AtomicBool = AtomicBool::new(false);

fn with_engine<T>(run: impl FnOnce(&mut Engine<CHost>) -> T) -> Option<T> {
    if IS_BUSY.swap(true, Ordering::Acquire) {
        return None;
    }
    // SAFETY: only the caller that found the flag clear gets here, until it clears the flag.
    let engine = unsafe { &mut *ENGINE.0.get() };
    let result = run(engine.get_or_insert_with(|| Engine::new(CHost::default(), MEMORY)));
    IS_BUSY.store(false, Ordering::Release);
    Some(result)
}

struct CText(Vec<u8>);

impl CText {
    fn new(text: &[u8]) -> Self {
        Self([text, b"\0"].concat())
    }

    fn as_ptr(&self) -> *const c_char {
        self.0.as_ptr().cast()
    }
}

fn filled(room: usize, fill: impl FnOnce(*mut c_char, c_int) -> c_int) -> Option<Vec<u8>> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(room).ok()?;
    buffer.resize(room, 0);
    let len = usize::try_from(fill(buffer.as_mut_ptr().cast(), room as c_int)).ok()?;
    buffer.truncate(len);
    Some(buffer)
}

fn text_from(room: usize, fill: impl FnOnce(*mut c_char, c_int) -> c_int) -> Option<Vec<u8>> {
    let mut was_found = false;
    let mut text = filled(room, |out, max| {
        was_found = fill(out, max) != 0;
        max
    })?;
    text.truncate(text.iter().position(|&byte| byte == 0).unwrap_or(text.len()));
    was_found.then_some(text)
}

fn places_from(most: usize, fill: impl FnOnce(*mut c_int, c_int) -> c_int) -> Vec<c_int> {
    let mut places = [0; MOST_ELEMENTS];
    let most = most.min(places.len());
    let count = fill(places.as_mut_ptr(), most as c_int);
    places[..usize::try_from(count).unwrap_or(0).min(most)].to_vec()
}

macro_rules! call_for {
    ($host:expr, $element:expr, $named:ident, $placed:ident ($($arg:expr),*)) => {{
        let functions = $host.functions;
        // SAFETY: the C side gave these functions, and every pointer is to a live buffer of the size passed with it.
        unsafe {
            match $element {
                Element::Named(name) => functions
                    .and_then(|functions| functions.$named)
                    .map(|function| function(CText::new(name).as_ptr(), $($arg),*)),
                Element::At(at) => {
                    functions.and_then(|functions| functions.$placed).map(|function| function(at, $($arg),*))
                }
            }
        }
    }};
}

macro_rules! call {
    ($host:expr, $name:ident ($($arg:expr),*)) => {
        // SAFETY: as in `call_for!`.
        $host.functions.and_then(|functions| functions.$name).map(|function| unsafe { function($($arg),*) })
    };
}

fn place(at: Option<c_int>) -> Option<i32> {
    at.filter(|&at| at >= 0)
}

fn to_records(messages: &[Message]) -> Vec<u8> {
    let mut records = Vec::new();
    for Message { is_binary, data } in messages {
        if records.len() + RECORD_HEADER + data.len() > MOST_REPLY {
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

impl Host for CHost {
    fn clock(&mut self) -> [i64; 6] {
        let mut now = rtc_time { sec: 0, min: 0, hour: 0, day: 1, month: 1, year: 1970 };
        // SAFETY: fills the structure in.
        unsafe { rtc_now(&raw mut now) };
        [now.year, now.month, now.day, now.hour, now.min, now.sec].map(i64::from)
    }

    fn random_seed(&mut self) -> u64 {
        // SAFETY: every x86-64 processor has a time-stamp counter.
        unsafe { core::arch::x86_64::_rdtsc() }
    }

    fn write(&mut self, text: &[u8]) -> bool {
        // SAFETY: the caller of `js_page_load` and its like gave the function.
        self.write.map(|write| unsafe { write(CText::new(text).as_ptr()) }).is_some()
    }

    fn title(&mut self) -> Vec<u8> {
        text_from(MOST_TITLE, |out, max| call!(self, get_title(out, max)).unwrap_or(0)).unwrap_or_default()
    }

    fn set_title(&mut self, title: &[u8]) {
        call!(self, set_title(CText::new(title).as_ptr()));
    }

    fn stored(&mut self, key: &[u8]) -> Option<Vec<u8>> {
        let value = call!(self, stored(CText::new(key).as_ptr())).filter(|value| !value.is_null())?;
        // SAFETY: the storage gives a C string that stays until the next call into it.
        Some(unsafe { text(value) }.to_vec())
    }

    fn store(&mut self, key: &[u8], value: &[u8]) {
        call!(self, store(CText::new(key).as_ptr(), CText::new(value).as_ptr()));
    }

    fn remove_stored(&mut self, key: &[u8]) {
        call!(self, remove_stored(CText::new(key).as_ptr()));
    }

    fn clear_stored(&mut self) {
        call!(self, clear_stored());
    }

    fn content(&mut self, element: Element, kind: Content) -> Vec<u8> {
        let content = text_from(MOST_CONTENT, |out, max| {
            call_for!(self, element, content, content_at(out, max, kind as c_int)).map_or(0, |_| 1)
        });
        content.unwrap_or_default()
    }

    fn set_content(&mut self, element: Element, kind: Content, value: &[u8]) {
        call_for!(self, element, set_content, set_content_at(CText::new(value).as_ptr(), kind as c_int));
    }

    fn attribute(&mut self, element: Element, name: &[u8]) -> Option<Vec<u8>> {
        text_from(MOST_ATTRIBUTE, |out, max| {
            call_for!(self, element, attribute, attribute_at(CText::new(name).as_ptr(), out, max)).unwrap_or(0)
        })
    }

    fn set_attribute(&mut self, element: Element, name: &[u8], value: &[u8]) {
        let (name, value) = (CText::new(name), CText::new(value));
        call_for!(self, element, set_attribute, set_attribute_at(name.as_ptr(), value.as_ptr()));
    }

    fn remove_attribute(&mut self, element: Element, name: &[u8]) {
        call_for!(self, element, remove_attribute, remove_attribute_at(CText::new(name).as_ptr()));
    }

    fn tag(&mut self, element: Element) -> Vec<u8> {
        text_from(MOST_ATTRIBUTE, |out, max| call_for!(self, element, tag, tag_at(out, max)).unwrap_or(0))
            .unwrap_or_default()
    }

    fn query(&mut self, selector: &[u8], most: usize) -> Vec<i32> {
        places_from(most, |out, max| call!(self, query(CText::new(selector).as_ptr(), out, max)).unwrap_or(0))
    }

    fn matches(&mut self, element: Element, selector: &[u8]) -> bool {
        call_for!(self, element, matches, matches_at(CText::new(selector).as_ptr())).is_some_and(|found| found != 0)
    }

    fn closest(&mut self, element: Element, selector: &[u8]) -> Option<i32> {
        place(call_for!(self, element, closest, closest_at(CText::new(selector).as_ptr())))
    }

    fn children(&mut self, element: Element) -> Vec<i32> {
        places_from(MOST_ELEMENTS, |out, max| call_for!(self, element, children, children_at(out, max)).unwrap_or(0))
    }

    fn parent(&mut self, element: Element) -> Option<i32> {
        place(call_for!(self, element, parent, parent_at()))
    }

    fn sibling(&mut self, element: Element, forward: bool) -> Option<i32> {
        place(call_for!(self, element, sibling, sibling_at(if forward { 1 } else { -1 })))
    }

    fn draw(&mut self, canvas: &[u8], drawing: &Drawing) {
        let [a, b, c, d] = drawing.numbers;
        let (color, text) = (CText::new(drawing.color), drawing.text.map(CText::new));
        let text = text.as_ref().map_or(core::ptr::null(), CText::as_ptr);
        let shape = drawing.shape as c_int;
        call!(
            self,
            draw(CText::new(canvas).as_ptr(), shape, a, b, c, d, color.as_ptr(), text, drawing.line_width)
        );
    }

    fn has_network(&self) -> bool {
        self.functions.is_some_and(|functions| functions.fetch.is_some())
    }

    fn fetch(&mut self, request: Request) -> Option<Reply> {
        let optional = [request.method, request.content_type, request.body].map(|text| text.map(CText::new));
        let [method, content_type, body] =
            optional.each_ref().map(|text| text.as_ref().map_or(core::ptr::null(), CText::as_ptr));
        let mut status = 0;
        let url = CText::new(request.url);
        let body = filled(MOST_REPLY, |out, max| {
            call!(self, fetch(url.as_ptr(), method, content_type, body, out, max, &raw mut status)).unwrap_or(-1)
        })?;
        Some(Reply { status, body })
    }

    fn events(&mut self, url: &[u8]) -> Option<Vec<u8>> {
        let mut status = 0;
        let url = CText::new(url);
        filled(MOST_REPLY, |out, max| call!(self, events(url.as_ptr(), out, max, &raw mut status)).unwrap_or(-1))
    }

    fn connect(&mut self, url: &[u8]) -> Option<i32> {
        let mut status = 0;
        place(call!(self, connect(CText::new(url).as_ptr(), &raw mut status)))
    }

    fn exchange(&mut self, socket: i32, sent: &[Message]) -> Option<Vec<Message>> {
        let sent = to_records(sent);
        let mut count = 0;
        let received = filled(MOST_REPLY, |out, max| {
            let (sent, size) = (sent.as_ptr().cast(), sent.len() as c_int);
            call!(self, exchange(socket, sent, size, out, max, &raw mut count)).unwrap_or(-1)
        })?;
        Some(from_records(&received, usize::try_from(count).unwrap_or(0)))
    }
}

fn give(outcome: Option<Outcome>, out: Buffer) -> c_int {
    let Some(outcome) = outcome else { return -1 };
    out.set(&outcome.output);
    if outcome.failed { -1 } else { outcome.output.len() as c_int }
}

fn with_writer<T>(write: Write, run: impl FnOnce(&mut Engine<CHost>) -> T) -> Option<T> {
    with_engine(|engine| {
        engine.host().write = write;
        let result = run(engine);
        engine.host().write = None;
        result
    })
}

export! {
    unsafe fn js_set_host(host: *const js_host, url: *const c_char) {
        with_engine(|engine| {
            engine.host().functions = host.as_ref();
            engine.set_location(text(url));
        });
    }
    unsafe fn js_run(source: *const c_char, out: *mut c_char, max: c_int) -> c_int {
        let out = Buffer::new(out, max);
        give(with_engine(|engine| engine.run(text(source), out.room())), out)
    }
    unsafe fn js_page_load(source: *const c_char, out: *mut c_char, max: c_int, write: Write) -> c_int {
        let out = Buffer::new(out, max);
        give(with_writer(write, |engine| engine.load(text(source), out.room())), out)
    }
    unsafe fn js_page_event(source: *const c_char, out: *mut c_char, max: c_int, write: Write) -> c_int {
        let out = Buffer::new(out, max);
        give(with_writer(write, |engine| engine.run_in_page(text(source), out.room())), out)
    }
    unsafe fn js_fire_event(
        id: *const c_char, kind: *const c_char, out: *mut c_char, max: c_int, write: Write,
    ) -> c_int {
        let out = Buffer::new(out, max);
        let outcome = with_writer(write, |engine| engine.fire(text(id), text(kind), out.room())).flatten();
        let was_handled = outcome.is_some();
        give(outcome, out);
        c_int::from(was_handled)
    }
}

export! {
    fn js_page_reset() {
        with_engine(Engine::close_page);
    }
}
