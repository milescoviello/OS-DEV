use core::ffi::c_int;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use super::sockets::Socket;
use crate::log;

const ERR_FAULT: c_int = -14;
const ERR_INVALID: c_int = -22;
const ERR_NO_SUCH_OPTION: c_int = -92;

const IP: c_int = 0;
const SOCKET: c_int = 1;
const TCP: c_int = 6;

const FLAGS_WITHOUT_EFFECT: [(c_int, c_int); 11] = [
    (SOCKET, 2),
    (SOCKET, 5),
    (SOCKET, 6),
    (SOCKET, 9),
    (SOCKET, 10),
    (SOCKET, 15),
    (SOCKET, 16),
    (TCP, 1),
    (IP, 8),
    (IP, 11),
    (IP, 15),
];

const TYPE: c_int = 3;
const ERROR: c_int = 4;
const SEND_BUFFER: c_int = 7;
const RECEIVE_BUFFER: c_int = 8;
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
const PROTOCOL: c_int = 38;
const FAMILY: c_int = 39;

const TYPE_OF_SERVICE: c_int = 1;
const TIME_TO_LIVE: c_int = 2;
const PATH_MTU: c_int = 10;
const USUAL_TIME_TO_LIVE: c_int = 64;

const SMALLEST_BUFFER: c_int = 2048;

#[derive(Clone, Copy, Default)]
pub struct Options {
    flags: u32,
    send_buffer: Option<c_int>,
    receive_buffer: Option<c_int>,
}

fn flag(level: c_int, option: c_int) -> Option<u32> {
    FLAGS_WITHOUT_EFFECT.iter().position(|&flag| flag == (level, option)).map(|place| 1 << place)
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

impl Options {
    fn set_flag(&mut self, flag: u32, is_on: bool) {
        self.flags = if is_on { self.flags | flag } else { self.flags & !flag };
    }
}

impl Socket {
    fn option(&self, level: c_int, option: c_int) -> Result<[c_int; 4], c_int> {
        let options = *self.options.lock();
        let room = self.room() as c_int;
        let one = match (level, option) {
            (SOCKET, TYPE) => self.type_number(),
            (SOCKET, ERROR | PROTOCOL) | (IP, TYPE_OF_SERVICE) => 0,
            (SOCKET, SEND_BUFFER) => options.send_buffer.unwrap_or(room),
            (SOCKET, RECEIVE_BUFFER) => options.receive_buffer.unwrap_or(room),
            (SOCKET, PEER) => self.program_of_peer().unwrap_or(0).max(0),
            (SOCKET, LEAST_TO_RECEIVE | LEAST_TO_SEND) => 1,
            (SOCKET, LINGER | RECEIVE_TIMEOUT | SEND_TIMEOUT) => 0,
            (SOCKET, IS_LISTENING) => self.is_listening().into(),
            (SOCKET, FAMILY) => self.family_number(),
            (IP, TIME_TO_LIVE) => USUAL_TIME_TO_LIVE,
            _ => match flag(level, option) {
                Some(flag) => (options.flags & flag != 0).into(),
                None => return Err(refuse(level, option)),
            },
        };
        Ok([one, 0, 0, 0])
    }

    pub fn get_option(&self, level: c_int, option: c_int, out: &mut [u8]) -> Result<usize, c_int> {
        const NUMBER: usize = size_of::<c_int>();
        let numbers = match (level, option) {
            (SOCKET, PEER) => 3,
            (SOCKET, LINGER) => 2,
            (SOCKET, RECEIVE_TIMEOUT | SEND_TIMEOUT) => 4,
            _ => 1,
        };
        let out = out.get_mut(..numbers * NUMBER).ok_or(ERR_FAULT)?;
        for (place, number) in out.as_chunks_mut().0.iter_mut().zip(self.option(level, option)?) {
            *place = number.to_ne_bytes();
        }
        Ok(numbers * NUMBER)
    }

    pub fn set_option(&self, level: c_int, option: c_int, value: &[u8]) -> Result<(), c_int> {
        let value = value.first_chunk().map(|value| c_int::from_ne_bytes(*value));
        match (level, option) {
            (SOCKET, SEND_BUFFER | RECEIVE_BUFFER | RECEIVE_BUFFER_WITHOUT_LIMIT) => {
                let wanted = value.ok_or(ERR_FAULT)?;
                if wanted < 0 {
                    return Err(ERR_INVALID);
                }
                let size = wanted.wrapping_mul(2).max(SMALLEST_BUFFER).min(self.room() as c_int);
                let mut options = self.options.lock();
                let place = if option == SEND_BUFFER { &mut options.send_buffer } else { &mut options.receive_buffer };
                *place = Some(size);
            }
            (SOCKET, LINGER | RECEIVE_TIMEOUT | SEND_TIMEOUT) => {}
            // Nothing comes to a netlink socket that its program did not ask for, so there is nothing to filter.
            (SOCKET, FILTER | NO_FILTER) if self.is_netlink() => {}
            (IP, TYPE_OF_SERVICE | TIME_TO_LIVE | PATH_MTU) => {}
            _ => {
                let flag = flag(level, option).ok_or_else(|| refuse(level, option))?;
                self.options.lock().set_flag(flag, value.unwrap_or(0) != 0);
            }
        }
        Ok(())
    }
}
