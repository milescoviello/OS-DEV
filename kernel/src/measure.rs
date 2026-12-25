use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::fmt::{self, Write};

use capi::export;
use capi::memory::slice;
use crypto::sha2::{Sha256, sha256};

use crate::lock::Lock;
use crate::text::Hex;

const REGISTERS: usize = 4;
const NAMES: [&str; REGISTERS] = ["PCR0 kernel ", "PCR1 apps   ", "PCR2        ", "PCR3        "];
const MOST_EVENTS: usize = 64;
const NAME: usize = 19;

type Hash = [u8; 32];

struct Event {
    register: usize,
    hash: Hash,
    name: [u8; NAME],
}

/// A register can only be extended, never set, so its value proves everything that was measured and in which order.
struct Measured {
    registers: [Hash; REGISTERS],
    events: Vec<Event>,
}

static MEASURED: Lock<Measured> = Lock::new(Measured { registers: [[0; 32]; REGISTERS], events: Vec::new() });

impl Measured {
    fn extend(&mut self, register: usize, hash: Hash, name: &[u8]) {
        let before = self.registers[register];
        self.registers[register] = Sha256::default().chain(&before).chain(&hash).finish();
        if self.events.len() < MOST_EVENTS && self.events.try_reserve(1).is_ok() {
            let mut event = Event { register, hash, name: [0; NAME] };
            event.name.iter_mut().zip(name).for_each(|(slot, &byte)| *slot = byte);
            self.events.push(event);
        }
    }

    fn print(&self, out: &mut impl Write) -> fmt::Result {
        writeln!(out, "software measured boot  (PCR = SHA256(PCR || measurement))")?;
        for (name, register) in NAMES.iter().zip(&self.registers) {
            writeln!(out, "{name}: {}", Hex(register))?;
        }
        writeln!(out, "event log ({} entries, replay to verify the PCRs):", self.events.len())?;
        for Event { register, hash, name } in &self.events {
            let name = name.split(|&byte| byte == 0).next().unwrap_or_default();
            let padding = 12usize.saturating_sub(name.len());
            writeln!(out, "  PCR{register}  {}{:padding$}{}", name.escape_ascii(), "", Hex(hash))?;
        }
        Ok(())
    }
}

export! {
    fn measure_init() { *MEASURED.lock() = Measured { registers: [[0; 32]; REGISTERS], events: Vec::new() } }
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    MEASURED.lock().print(out)
}

pub const PROGRAMS: usize = 1;

pub fn extend(register: usize, data: &[u8], name: &[u8]) {
    let hash = sha256(data);
    MEASURED.lock().extend(register, hash, name);
}

export! {
    unsafe fn measure_extend(register: c_int, data: *const c_void, len: u64, name: *const c_char) {
        let register = usize::try_from(register).unwrap_or(REGISTERS);
        if register < REGISTERS && !data.is_null() {
            let name = if name.is_null() { &[] } else { CStr::from_ptr(name).to_bytes() };
            extend(register, slice(data.cast(), len as usize), name);
        }
    }
}
