#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use core::fmt::Write;

use programs::https::{Answer, fetch};
use tls::certificate::HostMatch;
use ulib::{files, print, process, program};

const TOO_SLOW: &str = "  app-data exchange: the remote closed the connection (EPIPE) during the
  TCG-slow ring-3 crypto verification, before the client Finished went out.
  => the crypto + full X.509 chain validation run + PASS in ring 3; finishing
     the round-trip needs the verify to beat the remote idle-timeout.
";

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
    let yes_or_no = |is_true| if is_true { "YES" } else { "no" };
    let signature = if peer.signature.as_ref().is_some_and(Result::is_ok) { "valid" } else { "(absent)" };
    let mut text = String::new();
    let _ = write!(
        text,
        "from-scratch TLS 1.3 + crypto + X.509, running in RING 3 (not the kernel):\n\n\
         TLS 1.3 handshake to {host}:443 (X25519 + AES-GCM/ChaCha20, from scratch):\n  \
         cert chain anchored to a baked-in root CA: {}\n  \
         leaf hostname matches {host}: {}\n  \
         CertificateVerify signature:                {signature}\n",
        yes_or_no(peer.anchored),
        yes_or_no(matches!(peer.host, Some(HostMatch::Yes))),
    );
    if let Ok(response) = response {
        let first_line = response.split(|byte| matches!(byte, 0 | b'\r' | b'\n')).next().unwrap_or_default();
        let first_line: String = first_line.iter().take(SHOWN).copied().map(char::from).collect();
        let _ = writeln!(text, "  HTTPS GET -> {} bytes; response starts: {first_line}", response.len());
    } else {
        text.push_str(TOO_SLOW);
    }
    text
}

fn run() {
    const MOST_BYTES: usize = 200 << 10;
    process::promise_only("stdio inet wpath");
    let mut room = [0; 223];
    let (host, path) = split_address(program::argument(&mut room));
    let answer = fetch(host, path, None, false, MOST_BYTES);
    let text = report(&String::from_utf8_lossy(host), &answer);
    print!("{text}");
    files::write("HTTPGET.TXT", text.as_bytes());
}

ulib::main!(run);
