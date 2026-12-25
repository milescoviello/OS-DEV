use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

use shell::quote::unmarked;
use ulib::system::{Name, browse, fetch, fetch_securely, open_web_socket, serve_web_socket};
use ulib::{files, network};

use super::super::words::Words;
use super::Takes::*;
use super::network::text;
use super::{Command, Shell, say};

pub const COMMANDS: &[Command] = &[
    ("get", Something, get),
    ("headers", Something, headers),
    ("wget", Something, download),
    ("browse", Something, open_browser),
    ("wsget", Something, talk_to_socket),
    ("wsserve", Anything, serve_socket),
];

struct Page {
    is_secure: bool,
    host: Vec<u8>,
    path: Vec<u8>,
}

impl Page {
    fn first(words: &mut Words) -> Self {
        let is_secure = words.take(b"https://");
        if !is_secure {
            words.take(b"http://");
        }
        let rest = words.rest();
        let (host, rest) = rest.split_at(rest.iter().position(|byte| b"/ ".contains(byte)).unwrap_or(rest.len()));
        words.0 = rest;
        Self { is_secure, host: unmarked(host), path: b"/".to_vec() }
    }

    fn parse(words: &mut Words) -> Self {
        let page = Self::first(words);
        if !words.0.starts_with(b"/") {
            return page;
        }
        Self { path: words.next().unwrap_or_default(), ..page }
    }

    fn announce(&self, shell: &mut Shell, what: &str) {
        let start = if self.is_secure { " https://" } else { " http://" };
        say!(shell, what, start, self.host, self.path, " ...\n");
    }

    fn load(&self, most: usize) -> Option<Vec<u8>> {
        let load = if self.is_secure { fetch_securely } else { fetch };
        let mut room = vec![0; most];
        let len = text(&mut room, |room| load(Name(&self.host), Name(&self.path), room))?.len();
        room.truncate(len);
        Some(room)
    }
}

fn end_of_headers(answer: &[u8]) -> Option<usize> {
    answer.windows(4).position(|part| part == b"\r\n\r\n")
}

fn get(shell: &mut Shell, rest: &[u8]) {
    const LARGEST: usize = 8191;
    let mut words = Words(rest);
    let mut page = Page::first(&mut words);
    if !words.0.is_empty() {
        page.path = unmarked(words.0.strip_prefix(b" ").unwrap_or(words.0));
    }
    if page.host.is_empty() {
        return say!(shell, "usage: get [http(s)://]<host>[/path]\n");
    }
    page.announce(shell, "fetching");
    match page.load(LARGEST) {
        Some(answer) => say!(shell, format!("--- {} bytes ---\n", answer.len()), answer, "\n"),
        None => say!(shell, "get: failed (no net/DNS/connect)\n"),
    }
}

fn headers(shell: &mut Shell, rest: &[u8]) {
    const LARGEST: usize = 2047;
    let page = Page::parse(&mut Words(rest));
    if page.host.is_empty() {
        return say!(shell, "usage: headers [http(s)://]<host>[/path]\n");
    }
    page.announce(shell, "headers");
    match page.load(LARGEST) {
        Some(answer) => say!(shell, answer[..end_of_headers(&answer).map_or(answer.len(), |end| end + 2)], "\n"),
        None => say!(shell, "headers: failed (no net/DNS/connect)\n"),
    }
}

fn download(shell: &mut Shell, rest: &[u8]) {
    const LARGEST: usize = (1 << 20) - 1;
    let mut words = Words(rest);
    let page = Page::parse(&mut words);
    let Some(name) = words.next().filter(|_| !page.host.is_empty()) else {
        return say!(shell, "usage: wget [http(s)://]<host>[/path] <outfile>\n");
    };
    page.announce(shell, "downloading");
    let Some(answer) = page.load(LARGEST) else {
        return say!(shell, "wget: failed (no net/DNS/connect, or out of memory)\n");
    };
    let content = &answer[end_of_headers(&answer).map_or(0, |end| end + 4)..];
    if files::write(&name, content) {
        say!(shell, format!("saved {} bytes to ", content.len()), name, "\n");
    } else {
        say!(shell, "wget: write failed\n");
    }
}

fn open_browser(shell: &mut Shell, rest: &[u8]) {
    const LONGEST: usize = 127;
    let address = unmarked(rest);
    if address.len() > LONGEST {
        shell.error("browse: the address is longer than 127 bytes\n");
        shell.status = 1;
    } else {
        browse(Name(&address));
        say!(shell, "opening browser: ", address, "\n");
    }
}

const TEXT: u8 = 1;
const BYTES: u8 = 2;

/// The kernel takes a kind, a length of four bytes and the message, and answers in the same form.
fn message(text: &[u8]) -> Vec<u8> {
    let hex = matches!(text, [b'0', b'x' | b'X', ..]).then(|| &text[2..]);
    let digit = |byte: u8| char::from(byte).to_digit(16).unwrap_or(0) as u8;
    let (kind, content) = match hex {
        Some(hex) => (BYTES, hex.as_chunks::<2>().0.iter().map(|&[high, low]| digit(high) << 4 | digit(low)).collect()),
        None => (TEXT, text.to_vec()),
    };
    [&[kind], &(content.len() as u32).to_le_bytes()[..], &content].concat()
}

fn talk_to_socket(shell: &mut Shell, rest: &[u8]) {
    const LARGEST: usize = 8192;
    let mut words = Words(rest);
    let address = words.next().unwrap_or_default();
    let text = unmarked(words.rest());
    if address.is_empty() {
        return say!(shell, "usage: wsget ws://<host>[:port][/path] [message]\n");
    }
    let mut status = 0;
    let Some(socket) = open_web_socket(Name(&address), &mut status) else {
        return say!(shell, format!("wsget: connect/handshake failed (status {status})\n"));
    };
    let mut room = vec![0; LARGEST];
    let sent = message(if text.is_empty() { b"hi" } else { &text });
    let Some((mut rest, count)) = network::exchange(socket as i32, &sent, &mut room) else {
        return say!(shell, "wsget: exchange failed\n");
    };
    say!(shell, format!("wsget: connected (status {status}), replies={count}:\n"));
    for _ in 0..count {
        let [kind, a, b, c, d, after @ ..] = rest else { return };
        let Some((content, after)) = after.split_at_checked(u32::from_le_bytes([*a, *b, *c, *d]) as usize) else {
            return;
        };
        rest = after;
        if *kind == BYTES {
            say!(shell, format!("  <- (binary {} bytes) ", content.len()));
            content.iter().for_each(|byte| say!(shell, format!("{byte:02x}")));
            say!(shell, "\n");
        } else {
            say!(shell, "  <- ", content, "\n");
        }
    }
}

fn serve_socket(shell: &mut Shell, rest: &[u8]) {
    const USUAL_PORT: u32 = 8080;
    let port = Words(rest).digits().and_then(|port| u32::try_from(port).ok()).filter(|&port| port > 0);
    let port = port.unwrap_or(USUAL_PORT);
    say!(shell, format!("wsserve: listening for one WebSocket client on port {port} (~60s)...\n"));
    let (mut last, mut count) = ([0; 256], 0);
    if serve_web_socket(port, &mut last, &mut count).is_none() {
        say!(shell, "wsserve: no client connected / not a WebSocket handshake\n");
        shell.status = 1;
        return;
    }
    say!(shell, format!("wsserve: served 1 client, echoed {count} frame(s)"));
    if count > 0 {
        let last = last.split(|&byte| byte == 0).next().unwrap_or_default();
        say!(shell, "; last message: \"", last, "\"");
    }
    say!(shell, "\n");
}
