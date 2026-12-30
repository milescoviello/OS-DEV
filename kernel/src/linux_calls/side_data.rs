use alloc::vec::Vec;
use core::ffi::c_int;

use net::wire::Marks;

use super::addresses::internet_address;
use super::errors::*;
use crate::descriptors::programs::set_ends_at_exec;
use crate::descriptors::socket_programs as own;
use crate::net::datagrams::Datagram;
use crate::processes::capabilities::Capability::{Administer, SetGroups, SetUsers};
use crate::processes::{Process, identity};
use crate::timer::clock_chip;
use crate::user;

const HEADER: u64 = 16;
const WORD: u64 = size_of::<u64>() as u64;
const NUMBER: usize = size_of::<c_int>();
const MOST_FILES: usize = 253;
const LOOPBACK: u32 = 1;
const CARD: u32 = 2;
const SOL_SOCKET: u64 = 1;
const SOL_IP: u64 = 0;
const SOL_IP_6: u64 = 41;
const FILES: u64 = 1 << 32 | SOL_SOCKET;
const SENDER: u64 = 2 << 32 | SOL_SOCKET;
const TIME_IN_US: u64 = 29 << 32 | SOL_SOCKET;
const TIME_IN_NS: u64 = 35 << 32 | SOL_SOCKET;
const SERVICE: u64 = 1 << 32 | SOL_IP;
const HOPS: u64 = 2 << 32 | SOL_IP;
const OWN_ADDRESS: u64 = 8 << 32 | SOL_IP;
const FIRST_PLACE: u64 = 20 << 32 | SOL_IP;
const OWN_ADDRESS_6: u64 = 50 << 32 | SOL_IP_6;
const HOPS_6: u64 = 52 << 32 | SOL_IP_6;
const SERVICE_6: u64 = 67 << 32 | SOL_IP_6;

pub type Sender = [u32; 3];

pub const NOBODY: Sender = [0, 65_534, 65_534];

pub fn sender(process: Process) -> Sender {
    let who = identity::of(process);
    [process.id().cast_unsigned(), who.user.effective, who.group.effective]
}

#[derive(Default)]
pub struct Sent {
    pub files: Vec<c_int>,
    pub sender: Option<Sender>,
    hops: Option<u8>,
    service: Option<u8>,
}

impl Sent {
    pub fn read(process: Process, start: u64, len: u64) -> Result<Self, Errno> {
        let mut sent = Self::default();
        if start == 0 || len < HEADER {
            return Ok(sent);
        }
        user::is_range_ready(start, len).then_some(()).ok_or(EFAULT)?;
        let mut at = 0;
        while len.saturating_sub(at) >= HEADER {
            let mut words = [0; 2];
            user::read_words(start + at, &mut words).then_some(()).ok_or(EFAULT)?;
            let [part, kind] = words;
            if !(HEADER..=len - at).contains(&part) {
                return Err(EINVAL);
            }
            match kind {
                FILES => sent.add_files(start + at + HEADER, part - HEADER)?,
                SENDER => sent.sender = Some(claimed(process, start + at + HEADER, part - HEADER)?),
                HOPS | HOPS_6 => sent.hops = Some(small_number(start + at + HEADER, part - HEADER)?),
                SERVICE | SERVICE_6 => sent.service = Some(small_number(start + at + HEADER, part - HEADER)?),
                _ => {}
            }
            at += part.next_multiple_of(WORD);
        }
        Ok(sent)
    }

    pub fn has_marks(&self) -> bool {
        self.hops.is_some() || self.service.is_some()
    }

    pub fn marks_or(&self, usual: Marks) -> Marks {
        Marks { hops: self.hops.unwrap_or(usual.hops), service: self.service.unwrap_or(usual.service) }
    }

    fn add_files(&mut self, start: u64, len: u64) -> Result<(), Errno> {
        let count = len as usize / NUMBER;
        if self.files.len() + count > MOST_FILES {
            return Err(EINVAL);
        }
        let mut files = [[0; NUMBER]; MOST_FILES];
        user::read(start, files[..count].as_flattened_mut()).then_some(()).ok_or(EFAULT)?;
        self.files.try_reserve(count).map_err(|_| ENOMEM)?;
        self.files.extend(files[..count].iter().map(|&file| c_int::from_le_bytes(file)));
        Ok(())
    }
}

fn small_number(start: u64, len: u64) -> Result<u8, Errno> {
    let mut bytes = [0; NUMBER];
    let bytes = bytes.get_mut(..len as usize).filter(|bytes| matches!(bytes.len(), 1 | NUMBER)).ok_or(EINVAL)?;
    user::read(start, bytes).then_some(()).ok_or(EFAULT)?;
    let [value, rest @ ..] = bytes else { return Err(EINVAL) };
    if rest.iter().all(|&byte| byte == 0) { Ok(*value) } else { Err(EINVAL) }
}

/// The receiver believes what the kernel says, so a program can only name itself.
fn claimed(process: Process, start: u64, len: u64) -> Result<Sender, Errno> {
    let mut bytes = [[0; NUMBER]; 3];
    if len as usize != bytes.as_flattened().len() {
        return Err(EINVAL);
    }
    user::read(start, bytes.as_flattened_mut()).then_some(()).ok_or(EFAULT)?;
    let claims @ [id, user, group] = bytes.map(u32::from_le_bytes);
    let who = identity::of(process);
    let is_true = (id == process.id().cast_unsigned() || who.can(Administer))
        && (who.user.has(user) || who.can(SetUsers))
        && (who.group.has(group) || who.can(SetGroups));
    is_true.then_some(claims).ok_or(EPERM)
}

pub struct Room {
    start: u64,
    len: u64,
    used: u64,
    pub is_too_small: bool,
}

impl Room {
    pub fn new(start: u64, len: u64) -> Self {
        let is_there = start != 0 && len > 0 && user::prepare_write(start, len);
        Self { start, len: if is_there { len } else { 0 }, used: 0, is_too_small: false }
    }

    pub const fn used(&self) -> u64 {
        self.used
    }

    fn left(&self) -> u64 {
        self.len.saturating_sub(self.used)
    }

    fn end(&mut self, kind: u64, len: u64) -> Result<(), Errno> {
        user::write_words(self.start + self.used, &[len, kind]).then_some(()).ok_or(EFAULT)?;
        self.used = (self.used + len.next_multiple_of(WORD)).min(self.len);
        Ok(())
    }

    pub fn put(&mut self, kind: u64, data: &[u8]) -> Result<(), Errno> {
        let len = HEADER + data.len() as u64;
        if self.left() < len {
            self.is_too_small = true;
            return Ok(());
        }
        user::write(self.start + self.used + HEADER, data).then_some(()).ok_or(EFAULT)?;
        self.end(kind, len)
    }

    pub fn put_sender(&mut self, sender: Sender) -> Result<(), Errno> {
        self.put(SENDER, sender.map(u32::to_le_bytes).as_flattened())
    }

    pub fn put_files(&mut self, ends_at_exec: bool, mut next: impl FnMut() -> Option<c_int>) -> Result<(), Errno> {
        let most = self.left().saturating_sub(HEADER) / NUMBER as u64;
        let mut count = 0;
        while count < most
            && let Some(file) = next()
        {
            if ends_at_exec {
                set_ends_at_exec(file, true);
            }
            let place = self.start + self.used + HEADER + count * NUMBER as u64;
            user::write(place, &file.to_le_bytes()).then_some(()).ok_or(EFAULT)?;
            count += 1;
        }
        if count > 0 { self.end(FILES, HEADER + count * NUMBER as u64) } else { Ok(()) }
    }

    pub fn put_facts(&mut self, number: c_int, datagram: &Datagram) -> Result<(), Errno> {
        let wants = |level: u64, option| own::is_flag_set(number, level as c_int, option);
        let Marks { hops, service } = datagram.marks;
        self.put_time(number, datagram.arrived_ns)?;
        let card = if datagram.to.is_loopback() { LOOPBACK } else { CARD }.to_le_bytes();
        if wants(SOL_IP, 8) {
            self.put(OWN_ADDRESS, [card, datagram.to.0, datagram.to.0].as_flattened())?;
        }
        if wants(SOL_IP, 12) {
            self.put(HOPS, &u32::from(hops).to_le_bytes())?;
        }
        if wants(SOL_IP, 13) {
            self.put(SERVICE, &[service])?;
        }
        if wants(SOL_IP, 20)
            && let Some((_, port)) = own::own_place(number)
        {
            self.put(FIRST_PLACE, &internet_address((datagram.to, port)))?;
        }
        if wants(SOL_IP_6, 49) {
            let mut place = [0; 20];
            place[..16].copy_from_slice(&datagram.to.to_6());
            place[16..].copy_from_slice(&card);
            self.put(OWN_ADDRESS_6, &place)?;
        }
        if wants(SOL_IP_6, 51) {
            self.put(HOPS_6, &u32::from(hops).to_le_bytes())?;
        }
        if wants(SOL_IP_6, 66) {
            self.put(SERVICE_6, &u32::from(service).to_le_bytes())?;
        }
        Ok(())
    }

    fn put_time(&mut self, number: c_int, arrived_ns: u64) -> Result<(), Errno> {
        const NS_PER_SECOND: u64 = 1_000_000_000;
        let ns = clock_chip::ns_at_start() + arrived_ns;
        let wants = |option| own::is_flag_set(number, SOL_SOCKET as c_int, option);
        let time = |part: u64| [(ns / NS_PER_SECOND).to_le_bytes(), part.to_le_bytes()];
        if wants(35) {
            self.put(TIME_IN_NS, time(ns % NS_PER_SECOND).as_flattened())
        } else if wants(29) {
            self.put(TIME_IN_US, time(ns % NS_PER_SECOND / 1000).as_flattened())
        } else {
            Ok(())
        }
    }
}
