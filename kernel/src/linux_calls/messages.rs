use alloc::vec::Vec;
use core::ffi::c_int;

use super::addresses::{self, Shown};
use super::descriptors::write_some;
use super::errors::*;
use super::local_sockets::{read_name, write_name};
use super::side_data::{self, NOBODY, Room};
use super::sockets::{
    ASKS_FOR_ERRORS, JUST_TRIES, NETLINK_SIZE, PEEKS, Place, WHOLE_LENGTH, is_netlink, is_of_internet, netlink_address,
    next_answer, send_to,
};
use super::time::{Time, end_of_wait};
use super::{Arguments, calls};
use crate::descriptors::programs::{Sort, State, sort};
use crate::descriptors::{socket_programs as own, transfer};
use crate::ipc::mailbox::{self, Message};
use crate::processes::Process;
use crate::timer::Deadline;
use crate::user;

const HEADER: u64 = 56;
const HEADER_AND_LENGTH: u64 = 64;
const MOST_PARTS: u64 = 1024;
const CLOSE_AT_EXEC: u64 = 0x4000_0000;

struct Header {
    start: u64,
    name: u64,
    name_len: u32,
    parts: u64,
    part_count: u64,
    control: u64,
    control_len: u64,
}

impl Header {
    fn read(start: u64) -> Result<Self, Errno> {
        let mut words = [0; HEADER as usize / 8];
        user::read_words(start, &mut words).then_some(()).ok_or(EFAULT)?;
        let [name, name_len, parts, part_count, control, control_len, _] = words;
        if part_count > MOST_PARTS {
            return Err(EMSGSIZE);
        }
        if !user::is_range_ready(parts, part_count * size_of::<[u64; 2]>() as u64) {
            return Err(EFAULT);
        }
        Ok(Self { start, name, name_len: name_len as u32, parts, part_count, control, control_len })
    }

    fn write(&self, offset: u64, bytes: &[u8]) -> Result<(), Errno> {
        write(self.start + offset, bytes)
    }

    fn all_parts(&self) -> impl Iterator<Item = Result<[u64; 2], Errno>> {
        let addresses = (self.parts..).step_by(size_of::<[u64; 2]>()).take(self.part_count as usize);
        addresses.map(|address| {
            let mut part = [0; 2];
            if user::read_words(address, &mut part) { Ok(part) } else { Err(EFAULT) }
        })
    }

    fn len(&self) -> Result<usize, Errno> {
        self.all_parts().try_fold(0, |sum: usize, part| Ok(sum.saturating_add(part?[1] as usize)))
    }

    fn scatter(&self, data: &[u8]) -> Result<usize, Errno> {
        let mut rest = data;
        for part in self.all_parts() {
            let [start, len] = part?;
            let (now, later) = rest.split_at((len as usize).min(rest.len()));
            write(start, now)?;
            rest = later;
        }
        Ok(data.len() - rest.len())
    }

    fn room(&self) -> Room {
        Room::new(self.control, self.control_len)
    }

    fn side_data(&self) -> Result<side_data::Sent, Errno> {
        side_data::Sent::read(Process::current().ok_or(ESRCH)?, self.control, self.control_len)
    }

    fn receiver(&self, number: c_int) -> Result<Option<Place>, Errno> {
        if self.name == 0 || self.name_len == 0 {
            return Ok(None);
        }
        addresses::read(number, self.name, self.name_len as usize)?.map(Some).ok_or(ENETUNREACH)
    }
}

fn write(address: u64, bytes: &[u8]) -> Result<(), Errno> {
    if user::write(address, bytes) { Ok(()) } else { Err(EFAULT) }
}

fn has_datagrams(number: c_int) -> bool {
    matches!(sort(number), Some(Sort::Socket(State::Datagrams { .. })))
}

/// A stream may take less than it was offered, but a datagram is sent whole or not at all.
fn gather(header: &Header, most: usize) -> Result<Vec<u8>, Errno> {
    let mut data = Vec::new();
    let len = Some(header.len()?).filter(|&len| len <= most).ok_or(EMSGSIZE)?;
    data.try_reserve_exact(len).map_err(|_| ENOMEM)?;
    for part in header.all_parts() {
        let [start, len] = part?;
        let before = data.len();
        // The program can change the list meanwhile.
        if len as usize > most - before {
            return Err(EMSGSIZE);
        }
        data.resize(before + len as usize, 0);
        user::read(start, &mut data[before..]).then_some(()).ok_or(EFAULT)?;
    }
    Ok(data)
}

fn send_files(number: c_int, files: Vec<c_int>, len: usize, waits: bool) -> Result<(), Errno> {
    if files.is_empty() {
        return Ok(());
    }
    transfer::wait_for_room(number, len, files.len(), waits)?;
    if files.iter().all(|&file| own::pass_file(number, file).is_some()) { Ok(()) } else { Err(EBADF) }
}

fn send_message(number: c_int, header: &Header, waits: bool) -> Result<usize, Errno> {
    let process = Process::current().ok_or(ESRCH)?;
    let data = gather(header, mailbox::ROOM)?;
    let sent = header.side_data()?;
    let files = own::files_of(&sent.files).ok_or(EBADF)?;
    let has_name = header.name != 0 && header.name_len != 0;
    let to = if has_name { Some(read_name(process, header.name, header.name_len as usize)?) } else { None };
    to.as_ref().map_or(Ok(()), |to| to.check_reachable(process))?;
    let sender = sent.sender.unwrap_or_else(|| side_data::sender(process));
    let message = Message { data, files, from: None, sender: Some(sender) };
    Ok(transfer::send_message(number, to.as_ref().map(|to| &to.bytes[..]), message, waits)?)
}

fn receive_message(number: c_int, header: &Header, flags: u64) -> Result<usize, Errno> {
    let message = transfer::receive_message(number, flags & PEEKS != 0, flags & JUST_TRIES == 0)?;
    let len = header.scatter(&message.data)?;
    if header.name != 0 {
        let name_len = write_name(header.name, header.name_len as usize, message.from.as_ref())?;
        header.write(8, &name_len.to_le_bytes())?;
    }
    let mut room = header.room();
    if own::wants_sender(number) {
        room.put_sender(message.sender.unwrap_or(NOBODY))?;
    }
    let mut files = message.files.into_iter();
    room.put_files(flags & CLOSE_AT_EXEC != 0, || files.next().and_then(own::keep_file))?;
    let is_side_data_cut = files.next().is_some() || room.is_too_small;
    header.write(40, &room.used().to_le_bytes())?;
    header.write(48, &flags_of(flags, len < message.data.len(), is_side_data_cut).to_le_bytes())?;
    Ok(if flags & WHOLE_LENGTH != 0 { message.data.len() } else { len })
}

fn flags_of(asked: u64, is_cut: bool, is_side_data_cut: bool) -> u32 {
    const SIDE_DATA_WAS_CUT: u32 = 0x8;
    const DATA_WAS_CUT: u32 = 0x20;
    let flag = |is_set, flag| if is_set { flag } else { 0 };
    (asked & CLOSE_AT_EXEC) as u32 | flag(is_cut, DATA_WAS_CUT) | flag(is_side_data_cut, SIDE_DATA_WAS_CUT)
}

fn send_one(number: c_int, header: &Header, flags: u64) -> Result<usize, Errno> {
    let waits = flags & JUST_TRIES == 0;
    if own::mailbox(number).is_some() {
        return send_message(number, header, waits);
    }
    let sent = header.side_data()?;
    if !has_datagrams(number) {
        send_files(number, sent.files, header.len()?, waits)?;
        return write_stream(number, header, waits);
    }
    let data = gather(header, transfer::LARGEST_DATAGRAM)?;
    let to = header.receiver(number)?.or_else(|| own::peer_of(number).filter(|_| sent.has_marks()));
    match to {
        Some(to) => send_to(number, to, |usual| sent.marks_or(usual), &data),
        None => write_some(number, &data, waits),
    }
}

fn write_stream(number: c_int, header: &Header, waits: bool) -> Result<usize, Errno> {
    const MOST_AT_ONCE: usize = 64 << 10;
    if header.len()? <= MOST_AT_ONCE {
        return write_some(number, &gather(header, MOST_AT_ONCE)?, waits);
    }
    let mut total = 0;
    for part in header.all_parts() {
        let [start, len] = part?;
        match user::take_in_parts(start, len as usize, |data, _| write_some(number, data, waits)) {
            Ok(moved) => {
                total += moved;
                if moved < len as usize {
                    break;
                }
            }
            Err(error) if total == 0 => return Err(error),
            Err(_) => break,
        }
    }
    Ok(total)
}

fn read_stream(number: c_int, header: &Header, waits: bool, stays: bool) -> Result<usize, Errno> {
    const MOST: usize = 64 * 1024;
    let len = header.len()?;
    if let Some(Ok([start, only])) = header.all_parts().next().filter(|_| header.part_count == 1 && !stays) {
        return user::fill_in_parts(start, only as usize, |out, done| {
            Ok(transfer::read_part(number, out, waits && done == 0)?)
        });
    }
    let mut data = Vec::new();
    data.try_reserve_exact(len.min(MOST)).map_err(|_| ENOMEM)?;
    data.resize(len.min(MOST), 0);
    let read = if stays { transfer::look } else { transfer::read_part };
    let len = read(number, &mut data, waits)?;
    header.scatter(&data[..len])
}

fn read_datagram(
    number: c_int,
    header: &Header,
    room: &mut Room,
    [waits, stays]: [bool; 2],
) -> Result<(usize, Place, bool), Errno> {
    let datagram = transfer::receive_datagram(number, waits, stays)?;
    let len = header.scatter(&datagram.data)?;
    room.put_facts(number, &datagram)?;
    Ok((len, (datagram.from, datagram.from_port), len < datagram.data.len()))
}

fn receive_files(number: c_int, room: &mut Room, flags: u64) -> Result<bool, Errno> {
    room.put_files(flags & CLOSE_AT_EXEC != 0, || own::take_read_file(number))?;
    let are_cut = own::has_read_file(number);
    own::drop_read_files(number);
    Ok(are_cut)
}

/// The bytes of a stream do not say who wrote them, so it is whoever has the other end.
fn put_sender_of_stream(number: c_int, room: &mut Room) -> Result<(), Errno> {
    if own::wants_sender(number) && own::has_local_peer(number) {
        room.put_sender(own::program_of_peer(number).and_then(Process::find).map_or(NOBODY, side_data::sender))?;
    }
    Ok(())
}

fn receive_answer(number: c_int, header: &Header, flags: u64, waits: bool) -> Result<usize, Errno> {
    let answer = next_answer(number, flags, waits)?;
    let len = header.scatter(&answer)?;
    if header.name != 0 && header.name_len >= NETLINK_SIZE {
        write(header.name, &netlink_address(0))?;
        header.write(8, &NETLINK_SIZE.to_le_bytes())?;
    }
    header.write(40, &0u64.to_le_bytes())?;
    header.write(48, &flags_of(flags, len < answer.len(), false).to_le_bytes())?;
    Ok(if flags & WHOLE_LENGTH != 0 { answer.len() } else { len })
}

fn receive_one(number: c_int, header: &Header, flags: u64) -> Result<usize, Errno> {
    if is_netlink(number) {
        return receive_answer(number, header, flags, flags & JUST_TRIES == 0);
    }
    if own::mailbox(number).is_some() {
        return receive_message(number, header, flags);
    }
    if flags & ASKS_FOR_ERRORS != 0 && is_of_internet(number) {
        return Err(EAGAIN);
    }
    if header.len()? == 0 {
        return Err(EINVAL);
    }
    let (waits, stays) = (flags & JUST_TRIES == 0, flags & PEEKS != 0);
    let mut room = header.room();
    let (len, from, is_cut) = if has_datagrams(number) {
        let (len, from, is_cut) = read_datagram(number, header, &mut room, [waits, stays])?;
        (len, Some(from), is_cut)
    } else {
        own::drop_read_files(number);
        let len = read_stream(number, header, waits, stays)?;
        put_sender_of_stream(number, &mut room)?;
        (len, None, false)
    };
    if header.name != 0 {
        let write = |from| Shown::to_owner_of(number, from).write(header.name, header.name_len as usize);
        header.write(8, &from.map_or(Ok(0), write)?.to_le_bytes())?;
    }
    let is_side_data_cut = receive_files(number, &mut room, flags)? || room.is_too_small;
    header.write(40, &room.used().to_le_bytes())?;
    header.write(48, &flags_of(flags, is_cut, is_side_data_cut).to_le_bytes())?;
    Ok(len)
}

fn one(a: &Arguments, run: impl FnOnce(c_int, &Header) -> Result<usize, Errno>) -> Result<usize, Errno> {
    run(a.int(0), &Header::read(a.word(1))?)
}

fn many(
    a: &Arguments,
    end: Option<Deadline>,
    mut run: impl FnMut(c_int, &Header, u64) -> Result<usize, Errno>,
) -> Result<usize, Errno> {
    const WAITS_FOR_THE_FIRST: u64 = 0x1_0000;
    const MOST: usize = 64;
    let count = a.len(2).min(MOST);
    if count == 0 || !user::prepare_write(a.word(1), count as u64 * HEADER_AND_LENGTH) {
        return Err(EFAULT);
    }
    for index in 0..count {
        let start = a.word(1) + index as u64 * HEADER_AND_LENGTH;
        let len = Header::read(start).and_then(|header| {
            let later = if index > 0 && a.flag(3, WAITS_FOR_THE_FIRST) { JUST_TRIES } else { 0 };
            let len = run(a.int(0), &header, a.word(3) & !WAITS_FOR_THE_FIRST | later)?;
            header.write(HEADER, &(len as u32).to_le_bytes())
        });
        match len {
            Err(error) if index == 0 => return Err(error),
            Err(_) => return Ok(index),
            Ok(()) if end.is_some_and(Deadline::is_over) => return Ok(index + 1),
            Ok(()) => {}
        }
    }
    Ok(count)
}

calls! {
    sendmsg 46 |a| => one(a, |number, header| send_one(number, header, a.word(2)))?;
    recvmsg 47 |a| => one(a, |number, header| receive_one(number, header, a.word(2)))?;
    recvmmsg 299 |a| => {
        let end = a.has(4).then(|| end_of_wait(a.read::<Time>(4)?, false, false)).transpose()?;
        many(a, end, receive_one)?
    };
    sendmmsg 307 |a| => many(a, None, send_one)?;
}
