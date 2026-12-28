use alloc::vec::Vec;

use guests::messages::Message;
use guests::pit::Pit;
use guests::{io_apic, pic};

use super::chips::{Chips, Goal, MOST_ROUTES, Route};
use super::memory::Machine;
use super::requests::{read, read_number, read_words, write};
use crate::linux_calls::errors::*;
use crate::timer;

const CHIP_BYTES: usize = 520;
const CHIP_DATA: usize = 8;

fn write_chip(machine: &Machine, address: u64) -> Result<(), Errno> {
    let which = read_number(address)?;
    let mut bytes = [0; CHIP_BYTES];
    bytes[..4].copy_from_slice(&which.to_le_bytes());
    let mut fill = |chips: &mut Chips| {
        match which {
            0 | 1 => bytes[CHIP_DATA..][..pic::BYTES].copy_from_slice(&chips.pics.to_bytes(which as usize)),
            _ => bytes[CHIP_DATA..][..io_apic::BYTES].copy_from_slice(&chips.io_apic.to_bytes()),
        }
        Some(())
    };
    if which > 2 {
        return Err(EINVAL);
    }
    on_chips(machine, &mut fill)?;
    write(address, &bytes)
}

fn read_chip(machine: &Machine, address: u64) -> Result<(), Errno> {
    let bytes: [u8; CHIP_BYTES] = read(address)?;
    let data = &bytes[CHIP_DATA..];
    let (small, large) = (data.first_chunk().ok_or(EINVAL)?, data.first_chunk().ok_or(EINVAL)?);
    on_chips(machine, |chips| {
        match bytes[0] {
            which @ (0 | 1) => chips.pics.load(which.into(), small),
            2 => chips.io_apic.load(large),
            _ => return Some(Err(EINVAL)),
        }
        Some(Ok(()))
    })?
}

fn read_routes(address: u64) -> Result<Vec<Route>, Errno> {
    const WORDS: usize = 12;
    const TO_CHIP: u32 = 1;
    const TO_CPUS: u32 = 2;
    let count = read_number(address)? as usize;
    if count > MOST_ROUTES {
        return Err(EINVAL);
    }
    let mut routes = Vec::new();
    routes.try_reserve_exact(count).map_err(|_| ENOMEM)?;
    for at in (address + 8..).step_by(4 * WORDS).take(count) {
        let bytes: [u8; 4 * WORDS] = read(at)?;
        let word = |index: usize| u32::from_le_bytes(core::array::from_fn(|byte| bytes[4 * index + byte]));
        let goal = match (word(1), word(4)) {
            (TO_CHIP, chip @ (0 | 1)) if word(5) < 8 => Goal::Pic((8 * chip + word(5)) as u8),
            (TO_CHIP, 2) if (word(5) as usize) < io_apic::PINS => Goal::IoApic(word(5) as usize),
            (TO_CPUS, low) => Goal::Message(Message::from_device(low.into(), word(6))),
            _ => return Err(EINVAL),
        };
        routes.push(Route { line: word(0), goal });
    }
    Ok(routes)
}

fn on_chips<T>(machine: &Machine, run: impl FnOnce(&mut Chips) -> Option<T>) -> Result<T, Errno> {
    machine.chips.lock().as_mut().and_then(run).ok_or(ENXIO)
}

fn create(machine: &Machine) -> Result<(), Errno> {
    if machine.has_chips() {
        return Err(EEXIST);
    }
    if machine.has_cpus() {
        return Err(EINVAL);
    }
    let chips = Chips::new().ok_or(ENOMEM)?;
    *machine.chips.lock() = Some(chips);
    Ok(())
}

fn set_line(machine: &Machine, address: u64) -> Result<(), Errno> {
    let [both] = read_words(address)?;
    machine.set_line(both as u32, both >> 32 != 0).ok_or(ENXIO)
}

pub fn ask(machine: &Machine, request: u64, argument: u64) -> Result<(), Errno> {
    const CREATE: u64 = 0xAE60;
    const SET_LINE: u64 = 0x4008_AE61;
    const GET: u64 = 0xC208_AE62;
    const SET: u64 = 0x8208_AE63;
    const SET_ROUTES: u64 = 0x4008_AE6A;
    const CREATE_TIMER: u64 = 0x4040_AE77;
    const SET_FIRST_CPU: u64 = 0xAE78;
    const GET_TIMER: u64 = 0x8070_AE9F;
    const SET_TIMER: u64 = 0x4070_AEA0;
    const SEND_MESSAGE: u64 = 0x4020_AEA5;
    match request {
        CREATE => create(machine),
        SET_LINE => set_line(machine, argument),
        GET => write_chip(machine, argument),
        SET => read_chip(machine, argument),
        SET_ROUTES => {
            let routes = read_routes(argument)?;
            on_chips(machine, |chips| chips.set_routes(routes))
        }
        CREATE_TIMER => on_chips(machine, |chips| {
            chips.pit = Some(Pit::new(timer::ns()));
            Some(())
        }),
        SET_FIRST_CPU if argument == 0 => Ok(()),
        SET_FIRST_CPU => Err(EINVAL),
        GET_TIMER => write(argument, &on_chips(machine, |chips| Some(chips.pit.as_ref()?.to_bytes()))?),
        SET_TIMER => {
            let state = read(argument)?;
            on_chips(machine, |chips| {
                chips.pit.as_mut()?.load(&state, timer::ns());
                Some(())
            })
        }
        SEND_MESSAGE => {
            let [address, data, ..]: [u64; 4] = read_words(argument)?;
            machine.has_chips().then_some(()).ok_or(ENXIO)?;
            machine.send_from_device(address, data as u32);
            Ok(())
        }
        _ => Err(ENOTTY),
    }
}
