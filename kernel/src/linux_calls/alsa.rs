mod mixer;
mod parameters;

pub use mixer::control as control_mixer;
use parameters::{Impossible, Parameters};

use super::Arguments;
use super::errors::*;
use crate::audio::pcm::{Limits, Pcm, State};
use crate::audio::{self, Frame};
use crate::descriptors::pcm::Device;
use crate::descriptors::{Refusal, Step};
use crate::lock::with_interrupts;
use crate::timer::{self, clock_chip};
use crate::{task, user};

const PROTOCOL: i32 = 2 << 16 | 15;
const FRAME_BYTES: u64 = size_of::<Frame>() as u64;
const LOOK_AGAIN_MS: u64 = 5;

pub const INFO_SIZE: usize = 288;
const STATUS_SIZE: usize = 152;
const SOFTWARE_SIZE: usize = 136;
const POINTERS_SIZE: usize = 136;

const GET_PROTOCOL: u64 = 0x8004_4100;
const GET_INFO: u64 = 0x8120_4101;
const SET_STAMPS: u64 = 0x4004_4102;
const SET_CLOCK: u64 = 0x4004_4103;
const SET_OWN_PROTOCOL: u64 = 0x4004_4104;
const REFINE: u64 = 0xC260_4110;
const SET_UP: u64 = 0xC260_4111;
const GIVE_BACK: u64 = 0x4112;
const SET_SOFTWARE: u64 = 0xC088_4113;
const GET_STATUS: u64 = 0x8098_4120;
const GET_STATUS_WITH_WISHES: u64 = 0xC098_4124;
const GET_DELAY: u64 = 0x8008_4121;
const LOOK_AT_CARD: u64 = 0x4122;
const EXCHANGE_POINTERS: u64 = 0xC088_4123;
const GET_CHANNEL: u64 = 0x8018_4132;
const PREPARE: u64 = 0x4140;
const RESET: u64 = 0x4141;
const START: u64 = 0x4142;
const DROP: u64 = 0x4143;
const DRAIN: u64 = 0x4144;
const PAUSE: u64 = 0x4004_4145;
const GO_BACK: u64 = 0x4008_4146;
const RESUME: u64 = 0x4147;
const GO_FORWARD: u64 = 0x4008_4149;
const WRITE_FRAMES: u64 = 0x4018_4150;
const READ_FRAMES: u64 = 0x8018_4151;

impl From<Impossible> for Errno {
    fn from(_: Impossible) -> Self {
        EINVAL
    }
}

struct Record<const SIZE: usize>([u8; SIZE]);

impl<const SIZE: usize> Record<SIZE> {
    const fn new() -> Self {
        Self([0; SIZE])
    }

    fn put(&mut self, at: usize, bytes: &[u8]) -> &mut Self {
        self.0[at..at + bytes.len()].copy_from_slice(bytes);
        self
    }

    fn number(&mut self, at: usize, number: u32) -> &mut Self {
        self.put(at, &number.to_le_bytes())
    }

    fn long(&mut self, at: usize, number: u64) -> &mut Self {
        self.put(at, &number.to_le_bytes())
    }

    fn get_number(&self, at: usize) -> u32 {
        self.0[at..].first_chunk().map_or(0, |bytes| u32::from_le_bytes(*bytes))
    }

    fn get_long(&self, at: usize) -> u64 {
        self.0[at..].first_chunk().map_or(0, |bytes| u64::from_le_bytes(*bytes))
    }
}

fn info(records: bool) -> [u8; INFO_SIZE] {
    let mut info = Record::new();
    let name: &[u8] = if records { b"Microphone" } else { b"Speaker" };
    info.number(8, records.into()).put(16, name).put(80, name).put(160, b"subdevice #0").number(200, 1).number(204, 1);
    info.0
}

fn on<T>(device: &Device, run: impl FnOnce(&mut Pcm) -> T) -> Result<T, Errno> {
    device.on(run).ok_or(EBADFD)
}

fn stamp(device: &Device, ns: u64) -> [u64; 2] {
    const NS_PER_SECOND: u64 = 1_000_000_000;
    const TIME_OF_DAY: u32 = 0;
    let ns =
        if device.clock() == TIME_OF_DAY { ns + u64::from(clock_chip::seconds_at_start()) * NS_PER_SECOND } else { ns };
    [ns / NS_PER_SECOND, ns % NS_PER_SECOND]
}

fn delay(device: &Device) -> Result<i64, Errno> {
    let (state, available, len) = on(device, |pcm| (pcm.state(), pcm.available(), pcm.len()))?;
    match state {
        State::Late => Err(EPIPE),
        _ if device.records() => Ok(available as i64),
        State::Running | State::Draining => Ok((len as i64 - available as i64) + audio::frames_on_the_way() as i64),
        _ => Ok(len as i64 - available as i64),
    }
}

/// Without a buffer everything is zero, which is also the number of the state in which a device is then.
fn write_status(a: &Arguments, device: &Device) -> Result<(), Errno> {
    let mut status = Record::<STATUS_SIZE>::new();
    let delay = delay(device).unwrap_or(0);
    let now = stamp(device, timer::ns());
    device.on(|pcm| {
        let started = stamp(device, pcm.started_ns());
        status.number(0, pcm.state() as u32).long(8, started[0]).long(16, started[1]).long(24, now[0]).long(32, now[1]);
        status.long(40, pcm.program()).long(48, pcm.card()).long(56, delay.cast_unsigned());
        status.long(64, pcm.available()).long(72, pcm.available());
        status.number(88, pcm.state() as u32).long(112, now[0]).long(120, now[1]);
    });
    a.write(2, status.0)
}

fn set_up(a: &Arguments, device: &Device) -> Result<(), Errno> {
    let mut bytes = a.read(2)?;
    let mut parameters = Parameters::read(&bytes);
    let buffer = parameters.choose()?;
    device.set_up(buffer.len).ok_or(ENOMEM)?;
    on(device, |pcm| pcm.limits().least_available = buffer.period)?;
    parameters.write(&mut bytes);
    a.write(2, bytes)
}

fn set_software(a: &Arguments, device: &Device) -> Result<(), Errno> {
    let mut wishes = Record::<SOFTWARE_SIZE>(a.read(2)?);
    let [least_available, _, starts_at, stops_at] = [16, 24, 32, 40].map(|at| wishes.get_long(at));
    if least_available == 0 {
        return Err(EINVAL);
    }
    let end = on(device, |pcm| {
        *pcm.limits() = Limits { least_available, starts_at, stops_at };
        pcm.end()
    })?;
    const SINCE_CLOCKS: u32 = 2 << 16 | 12;
    if wishes.get_number(72) >= SINCE_CLOCKS {
        device.set_clock(wishes.get_number(76));
    }
    a.write(2, wishes.long(64, end).0)
}

fn exchange_pointers(a: &Arguments, device: &Device) -> Result<(), Errno> {
    const ONLY_ASKS_FOR_PROGRAM: u32 = 1 << 1;
    const ONLY_ASKS_FOR_LEAST: u32 = 1 << 2;
    const STATUS: usize = 8;
    const CONTROL: usize = 72;
    let mut pointers = Record::<POINTERS_SIZE>(a.read(2)?);
    let flags = pointers.get_number(0);
    let (program, least) = (pointers.get_long(CONTROL), pointers.get_long(CONTROL + 8));
    let now = stamp(device, timer::ns());
    let result: Option<Result<(), Errno>> = device.on(|pcm| {
        if flags & ONLY_ASKS_FOR_PROGRAM == 0 {
            pcm.set_program(program).ok_or(EINVAL)?;
        }
        if flags & ONLY_ASKS_FOR_LEAST == 0 {
            pcm.limits().least_available = least;
        }
        let state = pcm.state() as u32;
        pointers.number(STATUS, state).long(STATUS + 8, pcm.card()).long(STATUS + 16, now[0]).long(STATUS + 24, now[1]);
        pointers.number(STATUS + 32, state).long(STATUS + 40, now[0]).long(STATUS + 48, now[1]);
        pointers.long(CONTROL, pcm.program()).long(CONTROL + 8, pcm.limits().least_available);
        Ok(())
    });
    result.unwrap_or(Ok(()))?;
    a.write(2, pointers.0)
}

fn write_channel(a: &Arguments) -> Result<(), Errno> {
    const BITS_PER_SAMPLE: u32 = 16;
    let mut channel = Record::<24>(a.read(2)?);
    let number = channel.get_number(0);
    if number > 1 {
        return Err(EINVAL);
    }
    a.write(2, channel.long(8, 0).number(16, number * BITS_PER_SAMPLE).number(20, BITS_PER_SAMPLE * 2).0)
}

fn go(a: &Arguments, device: &Device, is_back: bool) -> Result<(), Errno> {
    let count = a.read::<u64>(2)?;
    a.write(2, on(device, |pcm| pcm.go(count, is_back))?)
}

fn drain(device: &Device, waits: bool) -> Result<(), Errno> {
    on(device, Pcm::drain)?;
    while on(device, |pcm| pcm.state())? == State::Draining {
        if !waits {
            return Err(EAGAIN);
        }
        if crate::wait::is_interrupted() {
            return Err(EINTR);
        }
        with_interrupts(|| task::sleep_ms(LOOK_AGAIN_MS));
    }
    Ok(())
}

/// The result goes into the structure, because `ioctl` has no room for a long one.
fn move_frames(a: &Arguments, device: &Device, waits: bool) -> Result<(), Errno> {
    const BYTES_AT_ONCE: u64 = 16 * 1024;
    let [_, start, count] = a.read::<[u64; 3]>(2)?;
    let bytes = count.checked_mul(FRAME_BYTES).ok_or(EINVAL)?;
    let mut done = 0;
    let result = loop {
        if done == bytes {
            break Ok(());
        }
        let address = start.checked_add(done).ok_or(EFAULT)?;
        let len = (bytes - done).min(BYTES_AT_ONCE) as usize;
        let step = if device.records() {
            let mut out = user::output(address, len).ok_or(EFAULT)?;
            let step = device.record(&mut out);
            if let Step::Done(Ok(len)) = step {
                out.give(len).ok_or(EFAULT)?;
            }
            step
        } else {
            device.play(&user::input(address, len).ok_or(EFAULT)?)
        };
        match step {
            Step::Done(Ok(len)) => done += len as u64,
            Step::Done(Err(Refusal::PeerIsGone)) => {
                break Err(if on(device, |pcm| pcm.state())? == State::Late { EPIPE } else { EBADFD });
            }
            _ if !waits => break Err(EAGAIN),
            _ if crate::wait::is_interrupted() => break Err(EINTR),
            _ => with_interrupts(|| task::sleep_ms(LOOK_AGAIN_MS)),
        }
    };
    a.write(2, done / FRAME_BYTES)?;
    if done > 0 { Ok(()) } else { result }
}

pub fn control(a: &Arguments, device: &Device, waits: bool) -> Result<(), Errno> {
    match a.request() {
        GET_PROTOCOL => a.write(2, PROTOCOL),
        GET_INFO => a.write(2, info(device.records())),
        SET_CLOCK => {
            device.set_clock(a.read::<i32>(2)?.cast_unsigned());
            Ok(())
        }
        SET_STAMPS | SET_OWN_PROTOCOL => Ok(()),
        REFINE => {
            let mut bytes = a.read(2)?;
            let mut parameters = Parameters::read(&bytes);
            parameters.refine()?;
            parameters.write(&mut bytes);
            a.write(2, bytes)
        }
        SET_UP => set_up(a, device),
        GIVE_BACK => {
            device.give_back();
            Ok(())
        }
        SET_SOFTWARE => set_software(a, device),
        GET_STATUS | GET_STATUS_WITH_WISHES => write_status(a, device),
        GET_DELAY => a.write(2, delay(device)?),
        LOOK_AT_CARD => delay(device).map(|_| ()),
        EXCHANGE_POINTERS => exchange_pointers(a, device),
        GET_CHANNEL => write_channel(a),
        PREPARE | RESET => on(device, Pcm::prepare),
        START => on(device, Pcm::start)?.ok_or(EBADFD),
        DROP => on(device, Pcm::drop_all),
        DRAIN => drain(device, waits),
        PAUSE => on(device, |pcm| pcm.pause(a.word(2) != 0))?.ok_or(EBADFD),
        GO_BACK => go(a, device, true),
        GO_FORWARD => go(a, device, false),
        WRITE_FRAMES if !device.records() => move_frames(a, device, waits),
        READ_FRAMES if device.records() => move_frames(a, device, waits),
        RESUME => Err(ENOSYS),
        _ => Err(ENOTTY),
    }
}
