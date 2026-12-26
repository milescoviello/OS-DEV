use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use crate::report::Report;

const DISPLAY: u32 = 1;
const REGISTRY: u32 = 2;
const DONE: u32 = 3;

struct Message {
    object: u32,
    kind: u32,
    words: Vec<u32>,
}

fn messages(bytes: &[u8]) -> (Vec<Message>, usize) {
    let (mut all, mut at) = (Vec::new(), 0);
    while let Some(words) = bytes.get(at..at + 8) {
        let word = |at: usize| u32::from_le_bytes([words[at], words[at + 1], words[at + 2], words[at + 3]]);
        let (object, len) = (word(0), (word(4) >> 16) as usize);
        let Some(rest) = bytes.get(at + 8..at + len) else { break };
        let words = rest.as_chunks().0.iter().map(|&word| u32::from_le_bytes(word)).collect();
        all.push(Message { object, kind: word(4) & 0xFFFF, words });
        at += len;
    }
    (all, at)
}

/// Asks for the globals and for a mark behind them, without `libwayland`.
fn ask() -> std::io::Result<Vec<u8>> {
    let mut socket = UnixStream::connect("/run/wayland-0")?;
    socket.set_read_timeout(Some(Duration::from_secs(10)))?;
    let request = [DISPLAY, 12 << 16 | 1, REGISTRY, DISPLAY, 12 << 16, DONE];
    socket.write_all(&request.map(u32::to_le_bytes).concat())?;
    let mut bytes = Vec::new();
    let is_whole = |bytes: &[u8]| {
        let (all, len) = messages(bytes);
        len == bytes.len() && all.iter().any(|message| message.object == DONE)
    };
    while !is_whole(&bytes) {
        let mut room = [0; 100];
        let len = socket.read(&mut room)?;
        if len == 0 {
            break;
        }
        bytes.extend(&room[..len]);
    }
    Ok(bytes)
}

pub fn lxwlraw(_: &[String]) -> i32 {
    let mut report = Report::new("LXWLRAW");
    let bytes = match ask() {
        Ok(bytes) => bytes,
        Err(error) => {
            report.fail(format_args!("the compositor: {error}"));
            return report.finish();
        }
    };
    let (all, len) = messages(&bytes);
    report.check_eq(len, bytes.len(), "the answer has whole messages only");
    let names: Vec<u32> =
        all.iter().filter(|one| (one.object, one.kind) == (REGISTRY, 0)).map(|one| one.words[0]).collect();
    report.check(names.len() > 5, format_args!("the compositor offers {} globals", names.len()));
    report.check(all.iter().any(|message| message.object == DONE), "the mark comes behind them");
    report.finish()
}
