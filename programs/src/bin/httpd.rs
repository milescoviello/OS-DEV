#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::vec::Vec;

use ulib::console::write;
use ulib::{files, network, print, sleep_ms};

const PORT: u16 = 80;

const PAGE_START: &str = "<!DOCTYPE html><html><head><title>OS-DEV</title>\
<style>body{font-family:sans-serif;max-width:42em;margin:2.5em auto;\
padding:0 1.2em;color:#243;line-height:1.55}\
h1{color:#1f56c6;margin-bottom:.2em}h2{color:#1f56c6;margin-top:1.4em}\
.tag{display:inline-block;background:#1f56c6;color:#fff;padding:2px 9px;\
border-radius:11px;font-size:.78em;vertical-align:middle}\
code{background:#eef1fb;padding:1px 5px;border-radius:3px}\
a{color:#1f56c6}\
pre{background:#f4f6fb;padding:.8em 1em;border-radius:6px;overflow:auto}\
footer{margin-top:2em;color:#789;font-size:.85em}</style></head><body>\
<h1>Hello from OS-DEV!</h1>\
<p><span class=tag>from scratch</span> &nbsp;This page is served live by \
an in-guest HTTP server on a hand-built x86-64 operating system, over its \
own TCP/IP stack and <code>e1000</code> driver \u{2014} rebuilt on every request, \
so the figures below are current as of this fetch.</p>\
<h2>System</h2><pre>";
const FILES_START: &str = "</pre><h2>Files on this disk</h2><pre>";
const PAGE_END: &str = "</pre><p>Fetch any file above by name, e.g. <code>/README.TXT</code>.</p>\
<footer>OS-DEV &middot; from-scratch x86-64 OS &middot; \
served live over its own TCP stack</footer></body></html>\n";

const TYPES: [(&[u8], &str); 9] = [
    (b".htm", "text/html"),
    (b".html", "text/html"),
    (b".svg", "image/svg+xml"),
    (b".css", "text/css"),
    (b".js", "text/javascript"),
    (b".json", "application/json"),
    (b".png", "image/png"),
    (b".bmp", "image/bmp"),
    (b"", "text/plain"),
];

fn system_facts(page: &mut Vec<u8>) {
    const MOST_BYTES: usize = 200;
    if let Some(uptime) = files::read_start("/proc/uptime", MOST_BYTES) {
        let seconds = uptime.split(|byte| matches!(byte, b' ' | b'\n')).next().unwrap_or_default();
        page.extend_from_slice(b"Uptime:    ");
        page.extend_from_slice(seconds);
        page.extend_from_slice(b" s\n");
    }
    page.extend(files::read_start("/proc/meminfo", MOST_BYTES).unwrap_or_default());
}

fn file_links(page: &mut Vec<u8>) {
    const MOST_BYTES: usize = 1 << 20;
    for line in files::list(MOST_BYTES).split_inclusive(|&byte| byte == b'\n') {
        let name_len = line.iter().position(|byte| matches!(byte, b' ' | b'\n')).unwrap_or(line.len());
        let (name, rest) = line.split_at(name_len);
        if name.is_empty() || name.ends_with(b"/") {
            page.extend_from_slice(name);
        } else {
            page.extend_from_slice(&[b"<a href=\"/", name, b"\">", name, b"</a>"].concat());
        }
        page.extend_from_slice(rest);
    }
}

fn front_page() -> Vec<u8> {
    let mut page = PAGE_START.as_bytes().to_vec();
    system_facts(&mut page);
    page.extend_from_slice(FILES_START.as_bytes());
    file_links(&mut page);
    page.extend_from_slice(PAGE_END.as_bytes());
    page
}

fn found(kind: &str, body: &[u8]) -> Vec<u8> {
    let len = body.len();
    let head = format!("HTTP/1.0 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n");
    [head.as_bytes(), body].concat()
}

fn serve_file(name: &[u8]) -> Vec<u8> {
    const MOST_BYTES: usize = 4 << 20;
    let is_safe =
        !name[1..].iter().any(|byte| matches!(byte, b'/' | b'\\')) && !name.windows(2).any(|two| two == b"..");
    let name = if is_safe { name } else { b"" };
    let file = if is_safe { files::read_start(name, MOST_BYTES) } else { None };
    if let Some(file) = file.filter(|file| !file.is_empty()) {
        let is_type = |(end, _): &&(&[u8], &str)| name.to_ascii_lowercase().ends_with(end);
        return found(TYPES.iter().find(is_type).map_or("text/plain", |(_, kind)| kind), &file);
    }
    let head = "HTTP/1.0 404 Not Found\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n404 Not Found: ";
    [head.as_bytes(), if name.is_empty() { b"(bad path)" } else { name }, b"\n"].concat()
}

fn answer(request: &[u8]) -> Vec<u8> {
    const LONGEST_NAME: usize = 95;
    let path = request.split(|&byte| byte == b' ').filter(|word| !word.is_empty()).nth(1).unwrap_or_default();
    let path = path.split(|byte| b"?\r\n".contains(byte)).next().unwrap_or_default();
    match &path[..path.len().min(LONGEST_NAME)] {
        b"/" => found("text/html", &front_page()),
        name @ [b'/', ..] => serve_file(name),
        _ => serve_file(b"/.."),
    }
}

fn run() -> i32 {
    const MOST_REQUESTS: usize = 400;
    print!("httpd: listening on TCP port 80\n");
    print!("httpd: curl the host-forwarded port (e.g. http://localhost:18080/)\n");
    print!("httpd: GET / for a live dashboard, or /FILENAME (e.g. /README.TXT) to fetch a file\n\n");
    let mut room = [0; 1023];
    let mut served = 0;
    for _ in 0..MOST_REQUESTS {
        let Some(request) = network::accept(PORT, &mut room).filter(|request| !request.is_empty()) else { continue };
        network::respond(&answer(request));
        print!("httpd: served ");
        write(request.split(|byte| matches!(byte, b'\r' | b'\n')).next().unwrap_or_default());
        print!("\n");
        served += 1;
    }
    print!("httpd: stopping.\n");
    sleep_ms(20_000);
    served
}

ulib::main!(run);
