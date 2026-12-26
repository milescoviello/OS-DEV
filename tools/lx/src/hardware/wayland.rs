use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use super::cards::shared_picture;
use crate::files::send;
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

fn connect() -> std::io::Result<UnixStream> {
    let socket = UnixStream::connect("/run/wayland-0")?;
    socket.set_read_timeout(Some(Duration::from_secs(10)))?;
    Ok(socket)
}

fn request(object: u32, kind: u32, words: &[u32]) -> Vec<u8> {
    let head = [object, (8 + 4 * words.len() as u32) << 16 | kind];
    head.iter().chain(words).copied().flat_map(u32::to_le_bytes).collect()
}

/// Asks for the globals and for a mark behind them, without `libwayland`.
fn ask(socket: &mut UnixStream) -> std::io::Result<Vec<u8>> {
    socket.write_all(&[request(DISPLAY, 1, &[REGISTRY]), request(DISPLAY, 0, &[DONE])].concat())?;
    read_until(socket, DONE)
}

fn read_until(socket: &mut UnixStream, object: u32) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let is_whole = |bytes: &[u8]| {
        let (all, len) = messages(bytes);
        len == bytes.len() && all.iter().any(|message| message.object == object)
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
    let bytes = match connect().and_then(|mut socket| ask(&mut socket)) {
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

fn text(words: &[u32]) -> Vec<u8> {
    let len = words[0] as usize;
    words[1..].iter().copied().flat_map(u32::to_le_bytes).take(len - 1).collect()
}

fn show_picture_of_card(report: &mut Report) -> std::io::Result<()> {
    let [compositor, surface, buffers, parameters, buffer]: [u32; 5] = [4, 5, 6, 7, 8];
    const ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
    let mut socket = connect()?;
    let bytes = ask(&mut socket)?;
    let globals: Vec<(Vec<u8>, u32)> = messages(&bytes)
        .0
        .iter()
        .filter(|one| (one.object, one.kind) == (REGISTRY, 0))
        .map(|one| (text(&one.words[1..]), one.words[0]))
        .collect();
    for (interface, version, id) in [(&b"wl_compositor"[..], 4, compositor), (b"zwp_linux_dmabuf_v1", 3, buffers)] {
        let Some((_, name)) = globals.iter().find(|(known, _)| known == interface) else {
            report.fail(format_args!("the compositor has no {}", interface.escape_ascii()));
            return Ok(());
        };
        let mut padded = [interface, b"\0"].concat();
        let len = padded.len() as u32;
        padded.resize(padded.len().next_multiple_of(4), 0);
        let name_words = padded.as_chunks().0.iter().map(|&word| u32::from_le_bytes(word));
        let words: Vec<u32> = [*name, len].into_iter().chain(name_words).chain([version, id]).collect();
        socket.write_all(&request(REGISTRY, 0, &words))?;
    }
    let (picture, [side, row_bytes]) = shared_picture().map_err(std::io::Error::from_raw_os_error)?;
    socket.write_all(&[request(compositor, 0, &[surface]), request(buffers, 1, &[parameters])].concat())?;
    let plane = request(parameters, 1, &[0, 0, row_bytes, 0x00FF_FFFF, u32::MAX]);
    send(&socket, &plane, Some(picture.as_fd())).map_err(std::io::Error::from_raw_os_error)?;
    let rest = [
        request(parameters, 3, &[buffer, side, side, ARGB8888, 0]),
        request(surface, 1, &[buffer, 0, 0]),
        request(surface, 6, &[]),
    ];
    socket.write_all(&rest.concat())?;
    let bytes = read_until(&mut socket, buffer)?;
    let is_released = messages(&bytes).0.iter().any(|one| (one.object, one.kind) == (buffer, 0));
    report.check(is_released, "the compositor takes a picture of the graphics card and gives the buffer back");
    Ok(())
}

pub fn lxwlcard(_: &[String]) -> i32 {
    let mut report = Report::new("LXWLCARD");
    if let Err(error) = show_picture_of_card(&mut report) {
        report.fail(format_args!("the compositor: {error}"));
    }
    report.finish()
}
