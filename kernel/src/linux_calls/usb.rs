use alloc::vec::Vec;

use usb::Data;
use usb::hub::Speed;

use super::Arguments;
use super::errors::*;
use crate::task;
use crate::usb::xhci::programs::{Device, Done, LARGEST, Refused, Result as Transferred};
use crate::user;
use crate::wait::is_interrupted;

const CONTROL: u64 = 0;
const SETUP: usize = 8;

const URB: usize = 56;
const STATUS: usize = 4;
const BUFFER: usize = 16;
const LENGTH: usize = 24;
const MOVED: usize = 28;
const FAILURES: usize = 40;

const PROTOCOL_FAILED: i32 = 71;
const DEVICE_IS_GONE: i32 = 108;

impl From<Refused> for Errno {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::IsGone => ENODEV,
            Refused::IsBusy => EBUSY,
            Refused::NotThere | Refused::Discarded => ENOENT,
            Refused::Wrong => EINVAL,
            Refused::NoMemory => ENOMEM,
            Refused::Stalled => EPIPE,
            Refused::Failed => EPROTO,
            Refused::TryAgain => EAGAIN,
            Refused::TooLate => ETIMEDOUT,
        }
    }
}

fn status_of(result: Transferred<usize>) -> (i32, usize) {
    match result {
        Ok(moved) => (0, moved),
        Err(Refused::Discarded) => (-2, 0),
        Err(Refused::Stalled) => (-32, 0),
        Err(Refused::IsGone) => (-DEVICE_IS_GONE, 0),
        Err(_) => (-PROTOCOL_FAILED, 0),
    }
}

fn read<const LEN: usize>(address: u64) -> Result<[u8; LEN], Errno> {
    let mut bytes = [0; LEN];
    user::read(address, &mut bytes).then_some(bytes).ok_or(EFAULT)
}

fn word(bytes: &[u8], at: usize) -> u32 {
    bytes[at..].first_chunk().map_or(0, |bytes| u32::from_le_bytes(*bytes))
}

fn long(bytes: &[u8], at: usize) -> u64 {
    bytes[at..].first_chunk().map_or(0, |bytes| u64::from_le_bytes(*bytes))
}

fn write(address: u64, bytes: &[u8]) -> Result<(), Errno> {
    user::write(address, bytes).then_some(()).ok_or(EFAULT)
}

fn control(device: &Device, setup: &[u8; SETUP], data: u64) -> Result<usize, Errno> {
    const FROM_DEVICE: u8 = 0x80;
    let len = usize::from(u16::from_le_bytes([setup[6], setup[7]]));
    if len == 0 {
        device.control(setup, Data::None)?;
        return Ok(0);
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|_| ENOMEM)?;
    bytes.resize(len, 0);
    if setup[0] & FROM_DEVICE == 0 {
        user::read(data, &mut bytes).then_some(()).ok_or(EFAULT)?;
        device.control(setup, Data::ToDevice(&bytes))?;
    } else {
        device.control(setup, Data::FromDevice(&mut bytes))?;
        write(data, &bytes)?;
    }
    Ok(len)
}

fn control_now(a: &Arguments, device: &Device) -> Result<usize, Errno> {
    let bytes: [u8; 24] = read(a.word(2))?;
    let setup = bytes.first_chunk().copied().unwrap_or_default();
    control(device, &setup, long(&bytes, 16))
}

fn send(device: &Device, endpoint: u8, mark: u64, start: u64, len: usize) -> Result<(), Errno> {
    if len > LARGEST {
        return Err(ENOMEM);
    }
    let submit = || device.submit(endpoint, mark, len, |at, part| user::read(start + at as u64, part));
    match submit() {
        Err(Refused::NotThere) => {
            device.claim_for(endpoint)?;
            Ok(submit()?)
        }
        result => Ok(result?),
    }
}

fn give_input(done: &Done, start: u64) -> Result<(), Errno> {
    done.copy_input(|at, part| user::write(start + at as u64, part)).then_some(()).ok_or(EFAULT)
}

fn bulk_now(a: &Arguments, device: &Device) -> Result<usize, Errno> {
    let bytes: [u8; 24] = read(a.word(2))?;
    let (endpoint, len, most_ms, start) = (bytes[0], word(&bytes, 4) as usize, word(&bytes, 8), long(&bytes, 16));
    let mark = a.word(2);
    send(device, endpoint, mark, start, len)?;
    let done = device.wait_for(mark, most_ms.into(), is_interrupted)?;
    give_input(&done, start)?;
    Ok(done.result?)
}

fn submit(a: &Arguments, device: &Device) -> Result<(), Errno> {
    const ISOCHRONOUS: u8 = 0;
    const FOR_CONTROL: u8 = 2;
    let address = a.word(2);
    let urb: [u8; URB] = read(address)?;
    let (kind, endpoint, start) = (urb[0], urb[1], long(&urb, BUFFER));
    let len = usize::try_from(word(&urb, LENGTH).cast_signed()).map_err(|_| EINVAL)?;
    match kind {
        ISOCHRONOUS => Err(EINVAL),
        FOR_CONTROL => {
            let setup: [u8; SETUP] = read(start)?;
            let result = match control(device, &setup, start + SETUP as u64) {
                Ok(moved) => Ok(moved),
                Err(EPIPE) => Err(Refused::Stalled),
                Err(error) => return Err(error),
            };
            Ok(device.note_done(address, result)?)
        }
        _ => send(device, endpoint, address, start, len),
    }
}

fn collect(a: &Arguments, device: &Device, waits: bool) -> Result<(), Errno> {
    const LOOK_AGAIN_MS: u64 = 1;
    let done = loop {
        match device.take_done() {
            Err(Refused::TryAgain) if waits => {}
            result => break result?,
        }
        if is_interrupted() {
            return Err(EINTR);
        }
        task::sleep_ms(LOOK_AGAIN_MS);
    };
    let (status, moved) = status_of(done.result);
    let start = long(&read::<URB>(done.mark)?, BUFFER);
    give_input(&done, start)?;
    write(done.mark + STATUS as u64, &status.to_le_bytes())?;
    write(done.mark + MOVED as u64, &(moved as u32).to_le_bytes())?;
    write(done.mark + FAILURES as u64, &[0; 4])?;
    write(a.word(2), &done.mark.to_le_bytes())
}

fn driver(a: &Arguments, device: &Device) -> Result<(), Errno> {
    const NAME: usize = 4;
    const ROOM: usize = 256;
    let interface = read::<NAME>(a.word(2))?[0];
    let name: &[u8] = match device.owner_of(interface) {
        Some(_) => b"usbfs",
        None if device.is_used_by_system() => b"osdev",
        None => return Err(ENODATA),
    };
    let mut bytes = [0; ROOM];
    bytes[..name.len()].copy_from_slice(name);
    write(a.word(2) + NAME as u64, &bytes)
}

fn change_driver(a: &Arguments, device: &Device) -> Result<(), Errno> {
    const DISCONNECTS: u32 = 0x5516;
    const CONNECTS: u32 = 0x5517;
    match word(&read::<16>(a.word(2))?, 4) {
        DISCONNECTS | CONNECTS if device.is_used_by_system() => Err(EBUSY),
        DISCONNECTS => Err(ENODATA),
        CONNECTS => Ok(()),
        _ => Err(ENOTTY),
    }
}

pub fn drive(a: &Arguments, device: &Device) -> Result<i32, Errno> {
    const USB: u64 = 0x55;
    const TAKES_ANY_LENGTH: i32 = 0x04 | 0x08;
    const LETS_REAP_AFTER_LOSS: i32 = 0x10;
    const CAN_CLAIM_AT_ONCE: i32 = 0x20;
    let (request, address) = (a.request(), a.word(2));
    if request >> 8 & 0xFF != USB {
        return Err(ENOTTY);
    }
    let number = || a.read::<i32>(2).and_then(|number| u8::try_from(number).map_err(|_| EINVAL));
    match request & 0xFF {
        CONTROL => return control_now(a, device).map(|moved| moved as i32),
        2 => return bulk_now(a, device).map(|moved| moved as i32),
        3 => device.go_on(number()?)?,
        4 => {
            let [interface, alternative]: [i32; 2] = a.read(2)?;
            let byte = |number: i32| u8::try_from(number).map_err(|_| EINVAL);
            device.choose_alternative(byte(interface)?, byte(alternative)?)?;
        }
        5 if number()? == device.configuration_number()? => {}
        5 => return Err(EINVAL),
        8 => driver(a, device)?,
        10 => submit(a, device)?,
        11 => device.discard(address)?,
        12 => collect(a, device, true)?,
        13 => collect(a, device, false)?,
        15 => device.claim(number()?)?,
        16 => device.release(number()?)?,
        17 => write(address, &[device.number, 0, 0, 0, u8::from(device.speed == Speed::Low), 0, 0, 0])?,
        18 => change_driver(a, device)?,
        21 => device.go_on(number()?)?,
        26 => a.write(2, TAKES_ANY_LENGTH | LETS_REAP_AFTER_LOSS | CAN_CLAIM_AT_ONCE)?,
        27 => device.claim(read::<4>(address)?[0])?,
        31 => {
            return Ok(match device.speed {
                Speed::Low => 1,
                Speed::Full => 2,
                Speed::High => 3,
                Speed::Super => 5,
            });
        }
        _ => return Err(ENOTTY),
    }
    Ok(0)
}
