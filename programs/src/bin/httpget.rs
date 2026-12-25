#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use core::fmt::Write;

use programs::https::{Answer, How, fetch};
use tls::Problem;
use ulib::{files, print, process, program};

fn split_address(address: &[u8]) -> (&[u8], &[u8]) {
    let schemes: [&[u8]; 2] = [b"https://", b"http://"];
    let address = schemes.into_iter().find_map(|scheme| address.strip_prefix(scheme)).unwrap_or(address);
    let host_end = address.iter().position(|&byte| byte == b'/').unwrap_or(address.len());
    match address.split_at(host_end) {
        (b"", b"") => (b"example.com", b"/"),
        (b"", path) => (b"example.com", path),
        (host, b"") => (host, b"/"),
        parts => parts,
    }
}

fn report(host: &str, Answer { response, peer }: &Answer) -> String {
    const SHOWN: usize = 40;
    let mut text = String::new();
    let _ = write!(
        text,
        "TLS 1.3 in ring 3, not in the kernel: X25519, AES-GCM or ChaCha20, and X.509\n\n\
         connection to {host}:443\n  \
         certificate: {}\n",
        peer.problem.map_or("signed by a known authority for this host, and in date", Problem::text)
    );
    match response {
        Ok(response) => {
            let first_line = response.split(|byte| matches!(byte, 0 | b'\r' | b'\n')).next().unwrap_or_default();
            let first_line: String = first_line.iter().take(SHOWN).copied().map(char::from).collect();
            let _ = writeln!(text, "  answer: {} bytes, starting with {first_line}", response.len());
        }
        Err(reason) => {
            let _ = writeln!(text, "  no answer: {reason}");
        }
    }
    text
}

fn run() {
    const MOST_BYTES: usize = 200 << 10;
    process::promise_only("stdio inet wpath");
    let argument = program::argument();
    let (host, path) = split_address(&argument);
    let how = How { is_stream: false, most: MOST_BYTES, accepts_unknown_root: false };
    let answer = fetch(host, path, None, how);
    let text = report(&String::from_utf8_lossy(host), &answer);
    print!("{text}");
    files::write("HTTPGET.TXT", text.as_bytes());
}

ulib::main!(run);
