use net::Address;
use net::tcp::Read;

use super::names;
use super::stream::Stream;
use crate::lock::Lock;

const READ_MS: u64 = 2000;

#[derive(Clone, Copy)]
enum Slot {
    Free,
    Taken,
    Connected(Stream),
}

static SLOTS: Lock<[Slot; 4]> = Lock::new([Slot::Free; 4]);

fn split(name: &[u8]) -> Option<(usize, &[u8])> {
    let end = name.iter().position(|&byte| byte == b'/')?;
    let index = core::str::from_utf8(&name[..end]).ok()?.parse().ok()?;
    let is_taken = SLOTS.lock().get(index).is_some_and(|slot| !matches!(slot, Slot::Free));
    is_taken.then_some((index, &name[end + 1..]))
}

fn stream(index: usize) -> Option<Stream> {
    match SLOTS.lock()[index] {
        Slot::Connected(stream) => Some(stream),
        _ => None,
    }
}

pub fn read(name: &[u8], out: &mut [u8]) -> Option<usize> {
    if name == b"clone" {
        let mut slots = SLOTS.lock();
        let index = slots.iter().position(|slot| matches!(slot, Slot::Free))?;
        slots[index] = Slot::Taken;
        let line = [b'0' + index as u8, b'\n'];
        let len = line.len().min(out.len());
        out[..len].copy_from_slice(&line[..len]);
        return Some(len);
    }
    let (index, b"data") = split(name)? else { return None };
    match stream(index)?.read(out, READ_MS) {
        Read::Data(len) => Some(len),
        Read::Nothing | Read::End => Some(0),
    }
}

fn connect(place: &[u8]) -> Option<Stream> {
    let end = place.iter().position(|byte| matches!(byte, b'!' | b':'))?;
    let port = core::str::from_utf8(&place[end + 1..]).ok()?.parse().ok().filter(|&port: &u16| port != 0)?;
    let address: Address = names::find(&place[..end])?;
    Stream::connect(address, port).ok()
}

fn put(index: usize, slot: Slot) {
    let before = core::mem::replace(&mut SLOTS.lock()[index], slot);
    if let Slot::Connected(stream) = before {
        stream.close();
    }
}

pub fn write(name: &[u8], data: &[u8]) -> Option<usize> {
    let (index, file) = split(name)?;
    match file {
        b"ctl" if data.starts_with(b"clo") => put(index, Slot::Free),
        b"ctl" if data.starts_with(b"con") => {
            let end = data.iter().position(|&byte| byte == b' ')?;
            put(index, Slot::Connected(connect(data[end..].trim_ascii())?));
        }
        b"data" => stream(index)?.write(data)?,
        _ => return None,
    }
    Some(data.len())
}
