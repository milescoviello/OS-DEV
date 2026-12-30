use core::ffi::c_int;
use core::ops::RangeInclusive;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use net::Address;
use net::tcp::{Close, Questions, ROOM_TO_RECEIVE, ROOM_TO_SEND, Rooms, Rules};
use net::wire::Marks;

use super::sockets::{Socket, State};
use crate::log;
use crate::net::sockets;
use crate::net::stream::{self, Wishes};
use crate::processes::capabilities::Capability::{ManageNetwork, UseRawPackets};
use crate::processes::{Process, identity};

const ERR_NOT_ALLOWED: c_int = -1;
const ERR_NOT_THERE: c_int = -2;
const ERR_FAULT: c_int = -14;
const ERR_INVALID: c_int = -22;
const ERR_DOMAIN: c_int = -33;
const ERR_NO_SUCH_OPTION: c_int = -92;
const ERR_NOT_SUPPORTED: c_int = -95;
const ERR_NOT_CONNECTED: c_int = -107;

const IP: c_int = 0;
const IP_6: c_int = 41;
const SOCKET: c_int = 1;
const TCP: c_int = 6;

const FLAGS: [(c_int, c_int); 24] = [
    (SOCKET, 2),
    (SOCKET, 5),
    (SOCKET, 6),
    ASKS_IDLE_PEER,
    (SOCKET, 10),
    (SOCKET, 15),
    WANTS_SENDER,
    (SOCKET, 29),
    (SOCKET, 35),
    (TCP, 1),
    WAITS_FOR_WHOLE_SEGMENTS,
    (TCP, 30),
    (IP, 8),
    (IP, 11),
    (IP, 12),
    (IP, 13),
    TAKES_ANY_ADDRESS,
    (IP, 20),
    (IP, 24),
    ONLY_6,
    (IP_6, 25),
    (IP_6, 49),
    (IP_6, 51),
    (IP_6, 66),
];

const WANTS_SENDER: (c_int, c_int) = (SOCKET, 16);
const ASKS_IDLE_PEER: (c_int, c_int) = (SOCKET, 9);
const WAITS_FOR_WHOLE_SEGMENTS: (c_int, c_int) = (TCP, 3);
pub const TAKES_ANY_ADDRESS: (c_int, c_int) = (IP, 15);
pub const ONLY_6: (c_int, c_int) = (IP_6, 26);

struct Number {
    at: (c_int, c_int),
    usual: c_int,
    allowed: RangeInclusive<c_int>,
}

const fn number(level: c_int, option: c_int, usual: c_int, allowed: RangeInclusive<c_int>) -> Number {
    Number { at: (level, option), usual, allowed }
}

const NUMBERS: [Number; 23] = [
    number(TCP, LARGEST_SEGMENT, NOT_CHOSEN, 88..=32_767),
    number(TCP, TIME_UNTIL_QUESTION, 7200, 1..=32_767),
    number(TCP, TIME_BETWEEN_QUESTIONS, 75, 1..=32_767),
    number(TCP, MOST_QUESTIONS, 9, 1..=127),
    number(TCP, WAITS_FOR_DATA, 0, 0..=c_int::MAX),
    number(TCP, ANSWERS_AT_ONCE, 1, 0..=c_int::MAX),
    number(TCP, LONGEST_WITHOUT_ANSWER, 0, 0..=c_int::MAX),
    number(IP, SERVICE, 0, 0..=255),
    number(IP, HOPS, 64, 1..=255),
    number(IP, PATH_MTU, 1, 0..=5),
    number(IP, HOPS_TO_GROUPS, 1, 0..=255),
    number(IP, HEARS_ITSELF, 1, 0..=255),
    number(IP_6, HOPS_6, 64, 0..=255),
    number(IP_6, HOPS_TO_GROUPS_6, 1, 0..=255),
    number(IP_6, HEARS_ITSELF_6, 1, 0..=1),
    number(IP_6, PATH_MTU_6, 1, 0..=5),
    number(IP_6, SERVICE_6, 0, 0..=255),
    number(IP_6, IS_NEVER_SPLIT, 0, c_int::MIN..=c_int::MAX),
    number(SOCKET, PRIORITY, 0, c_int::MIN..=c_int::MAX),
    number(SOCKET, MARK, 0, c_int::MIN..=c_int::MAX),
    number(SOCKET, LEAST_TO_RECEIVE, 1, 0..=c_int::MAX),
    number(TCP, LEAST_UNSENT, 0, 0..=c_int::MAX),
    number(TCP, MOST_HANDSHAKES, 6, 1..=127),
];

const NOT_CHOSEN: c_int = 0;
const LARGEST_SEGMENT: c_int = 2;
const TIME_UNTIL_QUESTION: c_int = 4;
const TIME_BETWEEN_QUESTIONS: c_int = 5;
const MOST_QUESTIONS: c_int = 6;
const MOST_HANDSHAKES: c_int = 7;
const WAITS_FOR_DATA: c_int = 9;
const ANSWERS_AT_ONCE: c_int = 12;
const CONGESTION: c_int = 13;
const LONGEST_WITHOUT_ANSWER: c_int = 18;
const LEAST_UNSENT: c_int = 25;

const SERVICE: c_int = 1;
const HOPS: c_int = 2;
const PATH_MTU: c_int = 10;
const MTU: c_int = 14;
const HOPS_TO_GROUPS: c_int = 33;
const HEARS_ITSELF: c_int = 34;

const HOPS_6: c_int = 16;
const HOPS_TO_GROUPS_6: c_int = 18;
const HEARS_ITSELF_6: c_int = 19;
const PATH_MTU_6: c_int = 23;
const IS_NEVER_SPLIT: c_int = 62;
const SERVICE_6: c_int = 67;

const TYPE: c_int = 3;
const ERROR: c_int = 4;
const SEND_BUFFER: c_int = 7;
const RECEIVE_BUFFER: c_int = 8;
const PRIORITY: c_int = 12;
const LINGER: c_int = 13;
const PEER: c_int = 17;
const LEAST_TO_RECEIVE: c_int = 18;
const LEAST_TO_SEND: c_int = 19;
const RECEIVE_TIMEOUT: c_int = 20;
const SEND_TIMEOUT: c_int = 21;
const IS_LISTENING: c_int = 30;
const RECEIVE_BUFFER_WITHOUT_LIMIT: c_int = 33;
const FILTER: c_int = 26;
const NO_FILTER: c_int = 27;
const MARK: c_int = 36;
const PROTOCOL: c_int = 38;
const FAMILY: c_int = 39;

const SMALLEST_BUFFER: c_int = 2048;
const CONTROL: [u8; 16] = *b"reno\0\0\0\0\0\0\0\0\0\0\0\0";
const INTERNET: c_int = 2;
const INTERNET_6: c_int = 10;

#[derive(Clone, Copy)]
pub struct Options {
    numbers: [c_int; NUMBERS.len()],
    flags: u32,
    send_buffer: Option<c_int>,
    receive_buffer: Option<c_int>,
    waits_ms: [u64; 2],
    lingers_s: Option<c_int>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            numbers: NUMBERS.map(|number| number.usual),
            flags: 0,
            send_buffer: None,
            receive_buffer: None,
            waits_ms: [0; 2],
            lingers_s: None,
        }
    }
}

fn place_of_number(level: c_int, option: c_int) -> Option<usize> {
    NUMBERS.iter().position(|number| number.at == (level, option))
}

fn flag(level: c_int, option: c_int) -> Option<u32> {
    FLAGS.iter().position(|&flag| flag == (level, option)).map(|place| 1 << place)
}

fn refuse(level: c_int, option: c_int) -> c_int {
    static REPORTED: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];
    let option = option.cast_unsigned();
    let bit = 1 << (option % u32::BITS);
    if let Some(reported) = REPORTED.get((option / u32::BITS) as usize)
        && reported.fetch_or(bit, Relaxed) & bit == 0
    {
        log!("[sock] option {option} of level {level} is not implemented: the program gets ENOPROTOOPT");
    }
    ERR_NO_SUCH_OPTION
}

fn wait_ms(value: &[u8]) -> Result<u64, c_int> {
    const US_PER_SECOND: i64 = 1_000_000;
    let ([seconds, us], _) = value.as_chunks::<8>().0.split_first_chunk().ok_or(ERR_INVALID)?;
    let [seconds, us] = [seconds, us].map(|bytes| i64::from_ne_bytes(*bytes));
    if !(0..US_PER_SECOND).contains(&us) {
        return Err(ERR_DOMAIN);
    }
    Ok(seconds.max(0).cast_unsigned().saturating_mul(1000).saturating_add(us.cast_unsigned().div_ceil(1000)))
}

impl Options {
    /// To linger for no time at all is how a program asks for a reset.
    pub fn way_to_close(&self) -> Close {
        if self.lingers_s == Some(0) { Close::AtOnce } else { Close::AfterSending }
    }

    fn rooms(&self) -> Rooms {
        let bytes = |size: Option<c_int>| size.and_then(|size| usize::try_from(size).ok());
        Rooms { to_send: bytes(self.send_buffer), to_receive: bytes(self.receive_buffer) }
    }

    fn number(&self, level: c_int, option: c_int) -> c_int {
        place_of_number(level, option).map_or(0, |place| self.numbers[place])
    }

    fn has(&self, (level, option): (c_int, c_int)) -> bool {
        flag(level, option).is_some_and(|flag| self.flags & flag != 0)
    }

    fn rules(&self) -> Rules {
        let number = |option| self.number(TCP, option);
        let ms = |option| u64::from(number(option).unsigned_abs()) * 1000;
        let questions = self.has(ASKS_IDLE_PEER).then(|| Questions {
            after_ms: ms(TIME_UNTIL_QUESTION),
            every_ms: ms(TIME_BETWEEN_QUESTIONS),
            most: number(MOST_QUESTIONS).unsigned_abs(),
        });
        let chosen = |option| Some(number(option)).filter(|&number| number != NOT_CHOSEN);
        Rules {
            rooms: self.rooms(),
            largest_segment: chosen(LARGEST_SEGMENT).map(|len| len as u16),
            waits_for_whole_segments: self.has(WAITS_FOR_WHOLE_SEGMENTS),
            questions,
            longest_without_answer_ms: chosen(LONGEST_WITHOUT_ANSWER).map(|ms| ms.unsigned_abs().into()),
        }
    }

    pub fn marks_towards(&self, to: Address) -> Marks {
        let number = |level, option| self.number(level, option) as u8;
        if to.is_of_6() {
            return Marks { hops: number(IP_6, HOPS_6), service: number(IP_6, SERVICE_6) };
        }
        let hops = if to.is_group() { HOPS_TO_GROUPS } else { HOPS };
        Marks { hops: number(IP, hops), service: number(IP, SERVICE) }
    }

    fn wishes_towards(&self, to: Address) -> Wishes {
        Wishes { rules: self.rules(), marks: self.marks_towards(to) }
    }

    fn shares_ports(&self) -> bool {
        const REUSE_ADDRESS: c_int = 2;
        const REUSE_PORT: c_int = 15;
        let flags = [REUSE_ADDRESS, REUSE_PORT].map(|option| flag(SOCKET, option).unwrap_or(0));
        self.flags & (flags[0] | flags[1]) != 0
    }

    pub fn longest_wait_ms(&self, is_write: bool) -> Option<u64> {
        Some(self.waits_ms[usize::from(is_write)]).filter(|&ms| ms != 0)
    }

    fn set_flag(&mut self, flag: u32, is_on: bool) {
        self.flags = if is_on { self.flags | flag } else { self.flags & !flag };
    }
}

impl Socket {
    pub fn take_options_of(&self, server: &Self) {
        let theirs = *server.options.lock();
        *self.options.lock() = theirs;
        self.apply_options(None);
    }

    pub fn wishes(&self) -> Wishes {
        self.options.lock().wishes_towards(self.own_place().map_or(Address::NONE, |(own, _)| own))
    }

    pub fn apply_options(&self, to: Option<Address>) {
        let options = *self.options.lock();
        let wishes = |peer: Option<Address>| options.wishes_towards(to.or(peer).unwrap_or(Address::NONE));
        match self.state() {
            State::Stream { socket, .. } => sockets::obey(socket, wishes(self.peer().map(|(peer, _)| peer))),
            State::Accepted { stream, .. } => stream.obey(wishes(stream.peer().map(|(peer, _)| peer))),
            State::Server { place } => stream::change_listener(place, options.wishes_towards(place.0)),
            _ => {}
        }
    }

    fn largest_segment(&self) -> c_int {
        const BEFORE_A_PEER_SAID: c_int = 536;
        let found = match self.state() {
            State::Stream { socket, .. } => sockets::largest_segment(socket),
            State::Accepted { stream, .. } => Some(stream.largest_segment()),
            _ => None,
        };
        let chosen = self.options.lock().number(TCP, LARGEST_SEGMENT);
        found.map_or(if chosen == NOT_CHOSEN { BEFORE_A_PEER_SAID } else { chosen }, c_int::from)
    }

    fn mtu(&self) -> Result<c_int, c_int> {
        const INSIDE: c_int = 65_535;
        const OUTSIDE: c_int = 1500;
        let peer = match self.state() {
            State::Accepted { stream, .. } => stream.peer(),
            _ => self.peer(),
        };
        let (to, _) = peer.ok_or(ERR_NOT_CONNECTED)?;
        Ok(if crate::net::is_inside(to) { INSIDE } else { OUTSIDE })
    }

    pub fn shares_ports(&self) -> bool {
        self.options.lock().shares_ports()
    }

    pub fn is_flag_set(&self, level: c_int, option: c_int) -> bool {
        self.options.lock().has((level, option))
    }

    pub fn wants_sender(&self) -> bool {
        self.is_flag_set(WANTS_SENDER.0, WANTS_SENDER.1)
    }

    fn option(&self, level: c_int, option: c_int) -> Result<[c_int; 4], c_int> {
        let is_known = match level {
            SOCKET => true,
            TCP => self.protocol_number() == TCP,
            IP => matches!(self.family_number(), INTERNET | INTERNET_6),
            IP_6 => self.family_number() == INTERNET_6,
            _ => false,
        };
        if !is_known {
            return Err(ERR_NOT_SUPPORTED);
        }
        let options = *self.options.lock();
        let room = self.room() as c_int;
        let one = match (level, option) {
            (SOCKET, TYPE) => self.type_number(),
            (SOCKET, ERROR) => self.take_error(),
            (SOCKET, PROTOCOL) => self.protocol_number(),
            (SOCKET, SEND_BUFFER) => options.send_buffer.unwrap_or(room),
            (SOCKET, RECEIVE_BUFFER) => options.receive_buffer.unwrap_or(room),
            (SOCKET, PEER) => self.program_of_peer().unwrap_or(0).max(0),
            (SOCKET, LEAST_TO_SEND) => 1,
            (SOCKET, LINGER) => {
                return Ok([options.lingers_s.is_some().into(), options.lingers_s.unwrap_or(0), 0, 0]);
            }
            (SOCKET, RECEIVE_TIMEOUT | SEND_TIMEOUT) => {
                let ms = options.waits_ms[usize::from(option == SEND_TIMEOUT)];
                let [seconds, us] = [ms / 1000, ms % 1000 * 1000];
                return Ok([seconds as c_int, (seconds >> 32) as c_int, us as c_int, 0]);
            }
            (SOCKET, IS_LISTENING) => self.is_listening().into(),
            (SOCKET, FAMILY) => self.family_number(),
            (TCP, LARGEST_SEGMENT) => self.largest_segment(),
            (IP, MTU) => self.mtu()?,
            _ => match (flag(level, option), place_of_number(level, option)) {
                (Some(flag), _) => (options.flags & flag != 0).into(),
                (None, Some(place)) => options.numbers[place],
                (None, None) => return Err(refuse(level, option)),
            },
        };
        let peer = (level, option) == (SOCKET, PEER);
        let who = peer.then(|| Process::find(one)).flatten().map(identity::of);
        Ok(match who {
            Some(who) => [one, who.user.effective as c_int, who.group.effective as c_int, 0],
            None => [one, 0, 0, 0],
        })
    }

    pub fn get_option(&self, level: c_int, option: c_int, out: &mut [u8]) -> Result<usize, c_int> {
        const NUMBER: usize = size_of::<c_int>();
        if (level, option) == (TCP, CONGESTION) && self.protocol_number() == TCP {
            let len = out.len().min(CONTROL.len());
            out[..len].copy_from_slice(&CONTROL[..len]);
            return Ok(len);
        }
        let numbers = match (level, option) {
            (SOCKET, PEER) => 3,
            (SOCKET, LINGER) => 2,
            (SOCKET, RECEIVE_TIMEOUT | SEND_TIMEOUT) => 4,
            _ => 1,
        };
        if numbers == 1 && out.len() < NUMBER {
            let value = self.option(level, option)?[0];
            let is_short = matches!(level, IP) && u8::try_from(value).is_ok();
            let len = if is_short { out.len().min(1) } else { out.len() };
            out[..len].copy_from_slice(&value.to_ne_bytes()[..len]);
            return Ok(len);
        }
        let out = out.get_mut(..numbers * NUMBER).ok_or(ERR_FAULT)?;
        for (place, number) in out.as_chunks_mut().0.iter_mut().zip(self.option(level, option)?) {
            *place = number.to_ne_bytes();
        }
        Ok(numbers * NUMBER)
    }

    /// The two lowest bits belong to TCP itself, and Linux does not let a program change them there.
    fn service_from(&self, value: c_int) -> c_int {
        const OF_TCP: c_int = 3;
        let own = if self.protocol_number() == TCP { OF_TCP } else { 0 };
        value & 0xFF & !own | self.options.lock().number(IP, SERVICE) & own
    }

    fn set_number(&self, place: usize, value: Option<c_int>) -> Result<(), c_int> {
        const BACK_TO_USUAL: c_int = -1;
        let Number { at, usual, allowed } = &NUMBERS[place];
        let value = value.ok_or(ERR_INVALID)?;
        let can = |capability| Process::current().is_some_and(|process| identity::can(process, capability));
        let is_allowed = match *at {
            (SOCKET, PRIORITY) => (0..=6).contains(&value) || can(ManageNetwork),
            (SOCKET, MARK) => can(ManageNetwork) || can(UseRawPackets),
            _ => true,
        };
        if !is_allowed {
            return Err(ERR_NOT_ALLOWED);
        }
        let can_go_back = matches!(*at, (IP | IP_6, HOPS | HOPS_TO_GROUPS | HOPS_6 | HOPS_TO_GROUPS_6 | SERVICE_6));
        let value = if can_go_back && value == BACK_TO_USUAL { *usual } else { value };
        let is_own = *at == (TCP, LARGEST_SEGMENT) && value == NOT_CHOSEN;
        let value = if *at == (IP, SERVICE) { self.service_from(value) } else { value };
        (allowed.contains(&value) || is_own).then_some(()).ok_or(ERR_INVALID)?;
        self.options.lock().numbers[place] = value;
        Ok(())
    }

    pub fn set_option(&self, level: c_int, option: c_int, value: &[u8]) -> Result<(), c_int> {
        if level == TCP && self.protocol_number() != TCP {
            return Err(if matches!(self.family_number(), INTERNET | INTERNET_6) {
                ERR_NO_SUCH_OPTION
            } else {
                ERR_NOT_SUPPORTED
            });
        }
        if level == IP_6 && self.family_number() != INTERNET_6 {
            return Err(ERR_NO_SUCH_OPTION);
        }
        if (level, option) == ONLY_6 && self.own_place().is_some_and(|(_, port)| port != 0) {
            return Err(ERR_INVALID);
        }
        let bytes = value;
        let short = value.first().filter(|_| level == IP).map(|&byte| byte.into());
        let value = value.first_chunk().map(|value| c_int::from_ne_bytes(*value)).or(short);
        match (level, option) {
            (SOCKET, SEND_BUFFER | RECEIVE_BUFFER | RECEIVE_BUFFER_WITHOUT_LIMIT) => {
                let wanted = value.ok_or(ERR_FAULT)?;
                if wanted < 0 {
                    return Err(ERR_INVALID);
                }
                let sends = option == SEND_BUFFER;
                let most = match self.protocol_number() {
                    TCP if sends => ROOM_TO_SEND,
                    TCP => ROOM_TO_RECEIVE,
                    _ => self.room(),
                };
                let size = wanted.saturating_mul(2).max(SMALLEST_BUFFER).min(most as c_int);
                let mut options = self.options.lock();
                *(if sends { &mut options.send_buffer } else { &mut options.receive_buffer }) = Some(size);
            }
            (SOCKET, RECEIVE_TIMEOUT | SEND_TIMEOUT) => {
                self.options.lock().waits_ms[usize::from(option == SEND_TIMEOUT)] = wait_ms(bytes)?;
            }
            (SOCKET, LINGER) => {
                let numbers = bytes.as_chunks().0.first_chunk().ok_or(ERR_INVALID)?;
                let [is_on, seconds] = numbers.map(c_int::from_ne_bytes);
                self.options.lock().lingers_s = (is_on != 0).then_some(seconds);
            }
            // Nothing comes to a netlink socket that its program did not ask for, so there is nothing to filter.
            (SOCKET, FILTER | NO_FILTER) if self.is_netlink() => {}
            (TCP, CONGESTION) => {
                let name = bytes.split(|&byte| byte == 0).next().unwrap_or_default();
                return CONTROL.starts_with(name).then_some(()).filter(|()| name.len() == 4).ok_or(ERR_NOT_THERE);
            }
            _ if let Some(place) = place_of_number(level, option) => self.set_number(place, value)?,
            _ => {
                let flag = flag(level, option).ok_or_else(|| refuse(level, option))?;
                self.options.lock().set_flag(flag, value.unwrap_or(0) != 0);
            }
        }
        self.apply_options(None);
        Ok(())
    }
}
