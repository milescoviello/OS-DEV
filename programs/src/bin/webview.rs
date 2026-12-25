#![no_std]
#![no_main]

extern crate alloc;

use alloc::sync::Arc;
use alloc::vec::Vec;

use browser::{Browser, Certificate, HttpRequest, Loaded, Platform, Surface, load};
use js::Message;
use programs::https::fetch;
use tls::Peer;
use tls::certificate::HostMatch;
use tls::https::Body;
use ulib::keys::Clicks;
use ulib::lock::Lock;
use ulib::time::{self, Date, Time};
use ulib::{Canvas, canvas, files, network, poll_key, process, program, sleep_ms, thread, uptime_ms};

const SIZE: [u16; 2] = [960, 720];
const LARGEST_RESPONSE: usize = 1 << 20;
const TEXT_RECORD: u8 = 1;
const BINARY_RECORD: u8 = 2;

fn send(request: &HttpRequest) -> (Option<Vec<u8>>, Option<Peer>, &'static str) {
    if !request.is_secure {
        let is_get = request.post.is_none();
        let page = is_get.then(|| network::fetch(request.host, request.path, LARGEST_RESPONSE)).flatten();
        return (page, None, "unknown");
    }
    let body = request.post.map(|post| Body { content_type: post.content_type, bytes: post.body });
    let answer = fetch(request.host, request.path, body, request.is_stream, LARGEST_RESPONSE);
    let failure = answer.response.as_ref().err().copied().unwrap_or("unknown");
    (answer.response.ok(), Some(answer.peer), failure)
}

fn to_records(messages: &[Message], most: usize) -> Vec<u8> {
    const HEADER: usize = 5;
    let mut records = Vec::new();
    for Message { is_binary, data } in messages {
        if records.len() + HEADER + data.len() > most {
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

struct Machine;

impl Platform for Machine {
    fn read_file(&mut self, name: &[u8], most: usize) -> Option<Vec<u8>> {
        files::read_start(name, most)
    }

    fn write_file(&mut self, name: &[u8], data: &[u8]) -> bool {
        files::write(name, data)
    }

    fn hundredths(&mut self) -> u64 {
        uptime_ms() / 10
    }

    fn clock(&mut self) -> [i64; 6] {
        let (Date { year, month, day }, Time { hour, minute, second }) = time::now();
        [year, month, day, hour, minute, second].map(i64::from)
    }

    fn random_seed(&mut self) -> u64 {
        let mut seed = [0; 8];
        if process::fill_with_random(&mut seed) { u64::from_le_bytes(seed) } else { uptime_ms() }
    }

    fn log(&mut self, _: &[u8]) {}

    fn request(&mut self, request: &HttpRequest) -> Option<Vec<u8>> {
        send(request).0
    }

    fn connect(&mut self, url: &[u8]) -> Option<i32> {
        network::open_web_socket(url)
    }

    fn exchange(&mut self, socket: i32, sent: &[Message]) -> Option<Vec<Message>> {
        const MOST_BYTES: usize = 128 << 10;
        let mut room = Vec::new();
        room.try_reserve_exact(MOST_BYTES).ok()?;
        room.resize(MOST_BYTES, 0);
        let (records, count) = network::exchange(socket, &to_records(sent, MOST_BYTES), &mut room)?;
        Some(from_records(records, count))
    }
}

fn certificate(peer: &Peer) -> Certificate {
    Certificate {
        name: peer.common_name.bytes().to_vec(),
        expiry: peer.not_after.bytes().to_vec(),
        is_anchored: peer.anchored,
        is_checked: peer.signature.as_ref().is_some_and(Result::is_ok),
        fits_host: matches!(peer.host, Some(HostMatch::Yes)),
    }
}

fn load_page(url: &[u8]) -> Loaded {
    let mut security = None;
    let mut failure = "unknown";
    let request = &mut |request: &HttpRequest| {
        let (response, peer, reason) = send(request);
        security = security.take().or_else(|| peer.as_ref().map(certificate));
        failure = reason;
        response
    };
    let loaded = load(request, url);
    Loaded { certificate: security, failure: failure.into(), ..loaded }
}

enum Work {
    Nothing,
    Load(Vec<u8>),
    Done(Loaded),
}

fn load_pages(work: &Lock<Work>) -> ! {
    const IDLE_MS: u32 = 20;
    loop {
        let wanted = work.with(|work| if let Work::Load(url) = work { Some(core::mem::take(url)) } else { None });
        if let Some(url) = wanted {
            let loaded = load_page(&url);
            work.with(|work| *work = Work::Done(loaded));
        }
        sleep_ms(IDLE_MS);
    }
}

fn pass_on(browser: &mut Browser<Machine>, work: &Lock<Work>) {
    let done = work.with(|work| match core::mem::replace(work, Work::Nothing) {
        Work::Done(loaded) => Some(loaded),
        other => {
            *work = other;
            None
        }
    });
    if let Some(loaded) = done {
        browser.deliver(loaded);
    }
    work.with(|work| {
        if let Work::Nothing = work
            && let Some(url) = browser.take_wanted()
        {
            *work = Work::Load(url);
        }
    });
}

fn run() -> Result<(), canvas::Error> {
    const LOADER_STACK: usize = 256 << 10;
    let mut canvas = Canvas::new(SIZE[0], SIZE[1])?;
    let mut room = [0; 1023];
    let mut browser = Browser::new(Machine, program::argument(&mut room));
    let work = Arc::new(Lock::new(Work::Nothing));
    let loader = Arc::clone(&work);
    thread::spawn(LOADER_STACK, move || load_pages(&loader));
    process::promise_only("stdio rpath wpath inet gfx thread");
    let mut clicks = Clicks::default();
    loop {
        pass_on(&mut browser, &work);
        browser.poll();
        browser.render(&mut Surface::new(canvas.pixels_mut(), SIZE[0].into()));
        canvas.show();
        if let Some(key) = poll_key() {
            browser.key(key);
        }
        if let Some([x, y]) = clicks.poll() {
            browser.click(x, y);
        }
        sleep_ms(25);
    }
}

ulib::main!(run);
