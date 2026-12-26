#![no_std]
#![no_main]

extern crate alloc;

use alloc::sync::Arc;
use alloc::vec::Vec;

use browser::{Browser, Certificate, HttpRequest, Loaded, Platform, Surface, Wanted, load};
use js::Message;
use programs::https::{How, fetch};
use tls::https::Body;
use tls::{Peer, Problem};
use ulib::keys::{self, Mouse};
use ulib::lock::Lock;
use ulib::time::{self, Date, Time};
use ulib::{Canvas, canvas, clipboard, files, network, poll_key, process, program, sleep_ms, thread, uptime_ms};

const SIZE: [u16; 2] = [960, 720];
const LARGEST_RESPONSE: usize = 1 << 20;
const TEXT_RECORD: u8 = 1;
const BINARY_RECORD: u8 = 2;

fn send(request: &HttpRequest, accepts_unknown_root: bool) -> (Option<Vec<u8>>, Option<Peer>, &'static str) {
    if !request.is_secure {
        let is_get = request.post.is_none();
        let page = is_get.then(|| network::fetch(request.host, request.path, LARGEST_RESPONSE)).flatten();
        return (page, None, "unknown");
    }
    let body = request.post.map(|post| Body { content_type: post.content_type, bytes: post.body });
    let how = How { is_stream: request.is_stream, most: LARGEST_RESPONSE, accepts_unknown_root };
    let answer = fetch(request.host, request.path, body, how);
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
        send(request, false).0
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
        is_trusted: peer.problem.is_none(),
    }
}

fn load_page(wanted: &Wanted) -> Loaded {
    let mut page: Option<(Vec<u8>, Option<Peer>, &'static str)> = None;
    let request = &mut |request: &HttpRequest| {
        let is_same_host = page.as_ref().is_none_or(|(host, ..)| host == request.host);
        let (response, peer, failure) = send(request, wanted.accepts_unknown_root && is_same_host);
        page.get_or_insert((request.host.to_vec(), peer, failure));
        response
    };
    let loaded = load(request, &wanted.url);
    let (_, peer, failure) = page.unwrap_or_default();
    let has_unknown_root = peer.as_ref().is_some_and(|peer| peer.problem == Some(Problem::UnknownRoot));
    Loaded { certificate: peer.as_ref().map(certificate), failure: failure.into(), has_unknown_root, ..loaded }
}

enum Work {
    Nothing,
    Load(Wanted),
    Done(Loaded),
}

fn load_pages(work: &Lock<Work>) -> ! {
    const IDLE_MS: u32 = 20;
    loop {
        let wanted = work.with(|work| if let Work::Load(wanted) = work { Some(wanted.clone()) } else { None });
        if let Some(wanted) = wanted {
            let loaded = load_page(&wanted);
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
            && let Some(wanted) = browser.take_wanted()
        {
            *work = Work::Load(wanted);
        }
    });
}

fn pass_on_mouse(browser: &mut Browser<Machine>, before: Mouse) -> Mouse {
    const MOST_PASTED: usize = 4096;
    let now = keys::mouse();
    let is_inside = now.x >= 0;
    let turns = keys::wheel_turns_up();
    if turns != 0 {
        browser.turn_wheel(turns);
    }
    let copied = match (now.is_left_down, before.is_left_down) {
        (true, false) if is_inside => browser.press(now.x, now.y),
        (true, true) if is_inside && [now.x, now.y] != [before.x, before.y] => {
            browser.drag(now.x, now.y);
            None
        }
        (false, true) => browser.release(),
        _ if is_inside && now.is_right_down && !before.is_right_down => browser.copy_link(now.x, now.y),
        _ => None,
    };
    if let Some(copied) = copied {
        clipboard::copy(&copied);
    }
    if is_inside && now.is_middle_down && !before.is_middle_down {
        browser.paste(clipboard::paste(&mut [0; MOST_PASTED]));
    }
    now
}

fn run() -> Result<(), canvas::Error> {
    const LOADER_STACK: usize = 256 << 10;
    let mut canvas = Canvas::new(SIZE[0], SIZE[1])?;
    let argument = program::argument();
    let mut browser = Browser::new(Machine, &argument);
    let work = Arc::new(Lock::new(Work::Nothing));
    let loader = Arc::clone(&work);
    thread::spawn(LOADER_STACK, move || load_pages(&loader));
    process::promise_only("stdio rpath wpath inet gfx thread");
    let mut mouse = Mouse::default();
    loop {
        pass_on(&mut browser, &work);
        browser.poll();
        canvas.follow_window()?;
        let width = canvas.size()[0];
        browser.render(&mut Surface::new(canvas.pixels_mut(), width));
        canvas.show();
        if let Some(key) = poll_key() {
            browser.key(key);
        }
        mouse = pass_on_mouse(&mut browser, mouse);
        sleep_ms(25);
    }
}

ulib::main!(run);
