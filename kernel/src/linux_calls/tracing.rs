use alloc::vec::Vec;
use core::ffi::c_int;

use super::errors::*;
use super::signals::{linux_mask, own_mask};
use super::{Arguments, calls};
use crate::processes::trace::{read_memory, write_memory};
use crate::processes::tracees::{self, Details, Goes, OPTIONS, Part, REGISTERS, Refused, Tracee};
use crate::processes::{Process, trace};
use crate::signals::Signal;
use crate::task::float_state;
use crate::task::watchpoints::WORDS as WATCHPOINT_WORDS;
use crate::user;

const WORD: usize = 8;
const SMALL_STATE: usize = 512;

impl From<Refused> for Errno {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::NotThere => ESRCH,
            Refused::NotAllowed => EPERM,
        }
    }
}

struct Request<'a> {
    a: &'a Arguments<'a>,
    tracer: Process,
    id: c_int,
    address: u64,
    data: u64,
}

fn write(address: u64, bytes: &[u8]) -> Result<(), Errno> {
    user::write(address, bytes).then_some(()).ok_or(EFAULT)
}

fn bytes_of(words: &[u64]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn words_of(bytes: &[u8]) -> [u64; REGISTERS] {
    let mut words = [0; REGISTERS];
    words.iter_mut().zip(bytes.as_chunks().0).for_each(|(word, bytes)| *word = u64::from_le_bytes(*bytes));
    words
}

impl Request<'_> {
    fn on_stopped<T>(&self, run: impl FnOnce(&mut Tracee) -> T) -> Result<T, Errno> {
        tracees::with_stopped(self.tracer, self.id, run).ok_or(ESRCH)
    }

    fn read<const LEN: usize>(&self) -> Result<[u8; LEN], Errno> {
        let mut bytes = [0; LEN];
        user::read(self.data, &mut bytes).then_some(bytes).ok_or(EFAULT)
    }

    fn signal(&self) -> Result<c_int, Errno> {
        let number = self.data as c_int;
        if number == 0 || Signal::new(number).is_some() { Ok(number) } else { Err(EIO) }
    }

    fn go_on(&self, goes: Goes) -> Result<(), Errno> {
        let signal = self.signal()?;
        self.on_stopped(|tracee| tracee.go_on(goes, signal))
    }

    fn peek(&self) -> Result<(), Errno> {
        let process = self.on_stopped(|tracee| tracee.process())?;
        let mut word = [0; WORD];
        if read_memory(process, self.address, &mut word) < WORD {
            return Err(EIO);
        }
        write(self.data, &word)
    }

    fn poke(&self) -> Result<(), Errno> {
        let process = self.on_stopped(|tracee| tracee.process())?;
        let len = write_memory(process, self.address, &self.data.to_le_bytes(), true);
        if len < WORD { Err(EIO) } else { Ok(()) }
    }

    fn registers(&self) -> Result<[u64; REGISTERS], Errno> {
        self.on_stopped(|tracee| tracee.registers())?.ok_or(EIO)
    }

    fn set_registers(&self, words: &[u64; REGISTERS]) -> Result<(), Errno> {
        self.on_stopped(|tracee| tracee.set_registers(words))?.ok_or(EIO)
    }

    /// The registers lie at the start of what Linux calls `struct user`.
    fn register_at_address(&self) -> Result<usize, Errno> {
        let index = usize::try_from(self.address).map_err(|_| EIO)? / WORD;
        if self.address.is_multiple_of(WORD as u64) && index < REGISTERS { Ok(index) } else { Err(EIO) }
    }

    fn watchpoint_at_address(&self) -> Option<usize> {
        const START: u64 = 848;
        let index = self.address.checked_sub(START).filter(|offset| offset.is_multiple_of(WORD as u64))? / WORD as u64;
        usize::try_from(index).ok().filter(|&index| index < WATCHPOINT_WORDS)
    }

    fn peek_register(&self) -> Result<(), Errno> {
        if let Some(index) = self.watchpoint_at_address() {
            return write(self.data, &self.on_stopped(|tracee| tracee.watchpoints().word(index))?.to_le_bytes());
        }
        write(self.data, &self.registers()?[self.register_at_address()?].to_le_bytes())
    }

    fn poke_register(&self) -> Result<(), Errno> {
        if let Some(index) = self.watchpoint_at_address() {
            return self.on_stopped(|tracee| tracee.watchpoints().set_word(index, self.data))?.ok_or(EINVAL);
        }
        let index = self.register_at_address()?;
        let mut words = self.registers()?;
        words[index] = self.data;
        self.set_registers(&words)
    }

    fn float_state(&self, is_whole: bool) -> Result<Vec<u8>, Errno> {
        self.on_stopped(|tracee| tracee.float_state(is_whole))?.ok_or(EIO)
    }

    fn set_float_state(&self, state: &[u8]) -> Result<(), Errno> {
        self.on_stopped(|tracee| tracee.set_float_state(state))
    }

    fn set_of_registers(&self, is_new: bool) -> Result<(), Errno> {
        const GENERAL: u64 = 1;
        const FLOAT: u64 = 2;
        const EXTENDED: u64 = 0x202;
        let [start, len] = self.a.read::<[u64; 2]>(3)?;
        let is_whole = match self.address {
            GENERAL | FLOAT => false,
            EXTENDED if float_state::is_whole() => true,
            _ => return Err(EINVAL),
        };
        if is_new {
            let most = if self.address == GENERAL { REGISTERS * WORD } else { float_state::size() };
            let mut bytes = Vec::new();
            let len = usize::try_from(len).unwrap_or(usize::MAX).min(most);
            bytes.try_reserve_exact(len).map_err(|_| ENOMEM)?;
            bytes.resize(len, 0);
            user::read(start, &mut bytes).then_some(()).ok_or(EFAULT)?;
            return match self.address {
                GENERAL => {
                    let mut all = bytes_of(&self.registers()?);
                    all[..len].copy_from_slice(&bytes);
                    self.set_registers(&words_of(&all))
                }
                _ if len < SMALL_STATE => Err(EINVAL),
                _ => self.set_float_state(&bytes),
            };
        }
        let bytes = if self.address == GENERAL { bytes_of(&self.registers()?) } else { self.float_state(is_whole)? };
        let len = usize::try_from(len).unwrap_or(usize::MAX).min(bytes.len());
        write(start, &bytes[..len])?;
        self.a.write(3, [start, len as u64])
    }

    fn call_facts(&self) -> Result<usize, Errno> {
        const FOR_64_BITS: u64 = 0xC000_003E;
        const AT_CALL: u64 = 1;
        const AFTER_CALL: u64 = 2;
        const LAST_ERROR: i64 = -4095;
        const LEN_AFTER_CALL: usize = 33;
        let (words, part) = self.on_stopped(|tracee| (tracee.registers(), tracee.part()))?;
        let words = words.ok_or(EIO)?;
        let [r10, r9, r8, rax] = [7, 8, 9, 10].map(|at| words[at]);
        let [rdx, rsi, rdi, call, rip] = [12, 13, 14, 15, 16].map(|at| words[at]);
        let start = [FOR_64_BITS << 32, rip, words[19]];
        let (kind, more) = match part {
            Part::BeforeCall => (AT_CALL, &[call, rdi, rsi, rdx, r10, r8, r9][..]),
            Part::AfterCall => {
                let is_error = (LAST_ERROR..0).contains(&rax.cast_signed());
                (AFTER_CALL, &[rax, is_error.into()][..])
            }
            Part::Elsewhere => (0, &[][..]),
        };
        let mut bytes = bytes_of(&start);
        bytes[0] = kind as u8;
        bytes.extend(bytes_of(more));
        if part == Part::AfterCall {
            bytes.truncate(LEN_AFTER_CALL);
        }
        let len = usize::try_from(self.address).unwrap_or(usize::MAX).min(bytes.len());
        write(self.data, &bytes[..len])?;
        Ok(bytes.len())
    }

    fn set_options(&self) -> Result<(), Errno> {
        let options = u32::try_from(self.data).ok().filter(|options| options & !OPTIONS == 0).ok_or(EINVAL)?;
        self.on_stopped(|tracee| tracee.options = options)
    }

    fn end(&self) -> Result<(), Errno> {
        const KILL: c_int = 9;
        self.on_stopped(|tracee| tracee.process()).map(|process| process.kill_by(KILL))
    }

    fn change_mask(&self, is_new: bool) -> Result<(), Errno> {
        if self.address != WORD as u64 {
            return Err(EINVAL);
        }
        if is_new {
            let mask = own_mask(u64::from_le_bytes(self.read()?));
            return self.on_stopped(|tracee| tracee.set_mask(mask));
        }
        write(self.data, &linux_mask(self.on_stopped(|tracee| tracee.mask())?).to_le_bytes())
    }
}

fn ptrace(a: &Arguments) -> Result<usize, Errno> {
    let tracer = a.process()?;
    let request = Request { a, tracer, id: a.int(1), address: a.word(2), data: a.word(3) };
    match a.word(0) {
        0 => tracees::trace_me(tracer).ok_or(EPERM)?,
        1 | 2 => request.peek()?,
        3 => request.peek_register()?,
        4 | 5 => request.poke()?,
        6 => request.poke_register()?,
        7 => request.go_on(Goes::Freely)?,
        8 => request.end()?,
        9 => request.go_on(Goes::OneStep)?,
        12 => write(request.data, &bytes_of(&request.registers()?))?,
        13 => request.set_registers(&words_of(&request.read::<{ REGISTERS * WORD }>()?))?,
        14 => write(request.data, &request.float_state(false)?)?,
        15 => request.set_float_state(&request.read::<SMALL_STATE>()?)?,
        16 => tracees::attach(tracer, request.id)?,
        17 => {
            let signal = request.signal()?;
            request.on_stopped(|tracee| tracee.release(signal))?;
        }
        24 => request.go_on(Goes::ToNextCall)?,
        0x4200 => request.set_options()?,
        0x4201 => write(request.data, &request.on_stopped(|tracee| tracee.message)?.to_le_bytes())?,
        0x4202 => write(request.data, &request.on_stopped(|tracee| tracee.details())?.ok_or(EINVAL)?)?,
        0x4203 => {
            let details: Details = request.read()?;
            request.on_stopped(|tracee| tracee.set_details(details))?;
        }
        0x4204 => request.set_of_registers(false)?,
        0x4205 => request.set_of_registers(true)?,
        0x420A => request.change_mask(false)?,
        0x420B => request.change_mask(true)?,
        0x420E => return request.call_facts(),
        _ => return Err(EIO),
    }
    Ok(0)
}

type Stretch = [u64; 2];

fn parts(a: &Arguments, at: usize) -> Result<Vec<Stretch>, Errno> {
    const MOST: usize = 1024;
    let count = a.len(at + 1);
    if count > MOST {
        return Err(EINVAL);
    }
    (0..count).map(|index| a.read_nth::<Stretch>(at, index).ok_or(EFAULT)).collect()
}

fn move_memory(a: &Arguments, is_write: bool) -> Result<u64, Errno> {
    let other = Process::find(a.int(0)).filter(|process| !process.has_ended()).ok_or(ESRCH)?;
    let (own, others) = (parts(a, 1)?, parts(a, 3)?);
    let (mut own, mut others) = (own.into_iter(), others.into_iter());
    let ([mut to, mut room], [mut from, mut left]) = ([0; 2], [0; 2]);
    let mut done = 0;
    loop {
        while room == 0 {
            let Some(next) = own.next() else { return Ok(done) };
            [to, room] = next;
        }
        while left == 0 {
            let Some(next) = others.next() else { return Ok(done) };
            [from, left] = next;
        }
        let len = room.min(left);
        let moved = trace::exchange(other, from, to, len, is_write).ok_or(EFAULT)?;
        done += moved;
        if moved < len {
            return if done == 0 { Err(EFAULT) } else { Ok(done) };
        }
        (to, room, from, left) = (to + len, room - len, from + len, left - len);
    }
}

calls! {
    ptrace 101 |a| => ptrace(a)?;
    process_vm_readv 310 |a| => move_memory(a, false)?;
    process_vm_writev 311 |a| => move_memory(a, true)?;
}
