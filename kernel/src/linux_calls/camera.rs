use usb::video::controls::{Ask, Control, Kind};
use usb::video::{Format, INTERVALS_PER_SECOND, Size};

use super::Arguments;
use super::errors::*;
use crate::camera::{self, Handle, Picture, Refused, Setting, Stage, chosen, facts, nearest};
use crate::descriptors::programs::on_camera;
use crate::mappings::programs::At;
use crate::mappings::{self, READ, Sharing, WRITE};
use crate::task;
use crate::user;
use crate::wait::is_interrupted;

const CAPTURE: u32 = 1;
const IN_MAPPED_MEMORY: u32 = 1;
const PROGRESSIVE: u32 = 1;
const DISCRETE: u32 = 1;
const BUFFER_STEP: u64 = 1 << 24;

const LARGEST: usize = 256;

impl From<Refused> for Errno {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::IsBusy => EBUSY,
            Refused::Wrong => EINVAL,
            Refused::NoMemory => ENOMEM,
            Refused::Failed => EIO,
            Refused::TryAgain => EAGAIN,
        }
    }
}

struct Record {
    bytes: [u8; LARGEST],
    len: usize,
    address: u64,
}

impl Record {
    fn read(a: &Arguments) -> Result<Self, Errno> {
        const COMES_FROM_PROGRAM: u64 = 1 << 30;
        let (request, address) = (a.request(), a.word(2));
        let len = (request >> 16 & 0x3FFF) as usize;
        let mut bytes = [0; LARGEST];
        let whole = bytes.get_mut(..len).ok_or(ENOTTY)?;
        if request & COMES_FROM_PROGRAM != 0 {
            user::read(address, whole).then_some(()).ok_or(EFAULT)?;
        }
        Ok(Self { bytes, len, address })
    }

    fn give_back(&self) -> Result<(), Errno> {
        user::write(self.address, &self.bytes[..self.len]).then_some(()).ok_or(EFAULT)
    }

    fn get(&self, at: usize) -> u32 {
        self.bytes[at..].first_chunk().map_or(0, |bytes| u32::from_le_bytes(*bytes))
    }

    fn set(&mut self, at: usize, value: u32) {
        self.bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn set_long(&mut self, at: usize, value: u64) {
        self.bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn set_text(&mut self, at: usize, room: usize, text: &str) {
        let len = text.len().min(room - 1);
        self.bytes[at..at + len].copy_from_slice(&text.as_bytes()[..len]);
    }

    fn clear_from(&mut self, at: usize) {
        self.bytes[at..self.len].fill(0);
    }

    fn check_is_capture(&self, at: usize) -> Result<(), Errno> {
        if self.get(at) == CAPTURE { Ok(()) } else { Err(EINVAL) }
    }
}

fn describe_device(record: &mut Record) {
    const VERSION: u32 = 6 << 16 | 1 << 8;
    const CAPTURES: u32 = 1;
    const HAS_LONG_FORMAT: u32 = 0x0020_0000;
    const STREAMS: u32 = 0x0400_0000;
    const TELLS_ABOUT_THIS_NODE: u32 = 0x8000_0000;
    let can = CAPTURES | HAS_LONG_FORMAT | STREAMS;
    record.clear_from(0);
    record.set_text(0, 16, "uvcvideo");
    record.set_text(16, 32, camera::name());
    record.set_text(48, 32, "usb-ehci-1.6");
    record.set(80, VERSION);
    record.set(84, can | TELLS_ABOUT_THIS_NODE);
    record.set(88, can);
}

fn format_named(name: u32) -> Option<&'static Format> {
    facts()?.formats.iter().find(|format| format.name == name.to_le_bytes())
}

fn describe_format(record: &mut Record) -> Result<(), Errno> {
    const IS_COMPRESSED: u32 = 1;
    record.check_is_capture(4)?;
    let format = facts().and_then(|camera| camera.formats.get(record.get(0) as usize)).ok_or(EINVAL)?;
    record.clear_from(8);
    record.set(8, if format.is_compressed() { IS_COMPRESSED } else { 0 });
    let text = match &format.name {
        b"MJPG" => "Motion-JPEG",
        b"YUYV" => "YUYV 4:2:2",
        name => str::from_utf8(name).unwrap_or("?"),
    };
    record.set_text(12, 32, text);
    record.set(44, u32::from_le_bytes(format.name));
    Ok(())
}

fn describe_size(record: &mut Record) -> Result<(), Errno> {
    let format = format_named(record.get(4)).ok_or(EINVAL)?;
    let size = format.sizes.get(record.get(0) as usize).ok_or(EINVAL)?;
    record.clear_from(8);
    for (at, value) in [(8, DISCRETE), (12, size.width.into()), (16, size.height.into())] {
        record.set(at, value);
    }
    Ok(())
}

fn describe_interval(record: &mut Record) -> Result<(), Errno> {
    let format = format_named(record.get(4)).ok_or(EINVAL)?;
    let is_it = |size: &&Size| [size.width, size.height].map(u32::from) == [record.get(8), record.get(12)];
    let size = format.sizes.iter().find(is_it).ok_or(EINVAL)?;
    let interval = *size.intervals.get(record.get(0) as usize).ok_or(EINVAL)?;
    record.clear_from(16);
    for (at, value) in [(16, DISCRETE), (20, interval), (24, INTERVALS_PER_SECOND)] {
        record.set(at, value);
    }
    Ok(())
}

fn show_setting(record: &mut Record, setting: Setting) -> Result<(), Errno> {
    const FROM_JPEG: u32 = 7;
    const AS_ON_SCREENS: u32 = 8;
    let (format, size) = chosen(setting).ok_or(EIO)?;
    let line = u32::from(size.width) * u32::from(format.bits_per_pixel) / 8;
    let colors = if format.is_compressed() { FROM_JPEG } else { AS_ON_SCREENS };
    let words = [
        u32::from(size.width),
        size.height.into(),
        u32::from_le_bytes(format.name),
        PROGRESSIVE,
        line,
        size.most_bytes,
        colors,
    ];
    record.clear_from(8);
    for (index, word) in words.into_iter().enumerate() {
        record.set(8 + index * 4, word);
    }
    Ok(())
}

fn choose_format(record: &mut Record, handle: &Handle, only_tries: bool) -> Result<(), Errno> {
    record.check_is_capture(0)?;
    let setting = nearest(record.get(16).to_le_bytes(), record.get(8), record.get(12)).ok_or(EIO)?;
    if !only_tries {
        handle.choose(setting)?;
    }
    show_setting(record, setting)
}

fn show_speed(record: &mut Record, interval: u32) {
    const CAN_BE_CHOSEN: u32 = 0x1000;
    record.clear_from(4);
    record.set(4, CAN_BE_CHOSEN);
    record.set(12, interval);
    record.set(16, INTERVALS_PER_SECOND);
}

fn choose_speed(record: &mut Record, handle: &Handle) -> Result<(), Errno> {
    record.check_is_capture(0)?;
    let (seconds, parts) = (u64::from(record.get(12)), u64::from(record.get(16)));
    let wanted = (seconds * u64::from(INTERVALS_PER_SECOND)).checked_div(parts).unwrap_or(0);
    let usual = || chosen(handle.setting()).map_or(INTERVALS_PER_SECOND, |(_, size)| size.usual_interval);
    let wanted = if wanted == 0 { usual() } else { u32::try_from(wanted).unwrap_or(u32::MAX) };
    let interval = handle.choose_interval(wanted)?;
    show_speed(record, interval);
    Ok(())
}

fn ask_for_buffers(record: &mut Record, handle: &Handle) -> Result<(), Errno> {
    const CAN_MAP: u32 = 1;
    record.check_is_capture(4)?;
    if record.get(8) != IN_MAPPED_MEMORY {
        return Err(EINVAL);
    }
    let count = handle.ask_for_buffers(record.get(0) as usize)?;
    record.set(0, count as u32);
    record.set(12, CAN_MAP);
    record.set(16, 0);
    Ok(())
}

fn show_buffer(record: &mut Record, handle: &Handle, index: usize) -> Result<(), Errno> {
    const IS_MAPPED: u32 = 1 << 0;
    const IS_QUEUED: u32 = 1 << 1;
    const IS_DONE: u32 = 1 << 2;
    const TIME_NEVER_JUMPS: u32 = 1 << 13;
    const NS_PER_SECOND: u64 = 1_000_000_000;
    let (Picture { stage, len, sequence, ns }, room) = handle.picture(index).ok_or(EINVAL)?;
    let stage = match stage {
        Stage::Mine => 0,
        Stage::Queued => IS_QUEUED,
        Stage::Done => IS_DONE,
    };
    record.clear_from(8);
    let place = (index as u64 * BUFFER_STEP) as u32;
    for (at, value) in [
        (0, index as u32),
        (4, CAPTURE),
        (8, len as u32),
        (12, stage | IS_MAPPED | TIME_NEVER_JUMPS),
        (16, PROGRESSIVE),
        (56, sequence),
        (60, IN_MAPPED_MEMORY),
        (64, place),
        (72, room as u32),
    ] {
        record.set(at, value);
    }
    record.set_long(24, ns / NS_PER_SECOND);
    record.set_long(32, ns % NS_PER_SECOND / 1000);
    Ok(())
}

fn check_buffer(record: &Record) -> Result<usize, Errno> {
    record.check_is_capture(4)?;
    Ok(record.get(0) as usize)
}

fn take_picture(record: &mut Record, handle: &Handle, waits: bool) -> Result<(), Errno> {
    const LOOK_AGAIN_MS: u64 = 2;
    check_buffer(record)?;
    let index = loop {
        match handle.take() {
            Err(Refused::TryAgain) if waits => {}
            result => break result?,
        }
        if is_interrupted() {
            return Err(EINTR);
        }
        task::sleep_ms(LOOK_AGAIN_MS);
    };
    show_buffer(record, handle, index)
}

fn describe_input(record: &mut Record) -> Result<(), Errno> {
    const IS_CAMERA: u32 = 2;
    if record.get(0) != 0 {
        return Err(EINVAL);
    }
    record.clear_from(4);
    record.set_text(4, 32, "Camera 1");
    record.set(36, IS_CAMERA);
    Ok(())
}

fn known_control(number: u32) -> Result<&'static Control, Errno> {
    camera::controls().iter().find(|control| control.number == number).ok_or(EINVAL)
}

fn describe_control(record: &mut Record) -> Result<(), Errno> {
    const NEXT: u32 = 1 << 31;
    let wanted = record.get(0);
    let control = if wanted & NEXT != 0 {
        camera::controls().iter().find(|control| control.number > wanted & 0x0FFF_FFFF).ok_or(EINVAL)?
    } else {
        known_control(wanted)?
    };
    let kind = match control.kind {
        Kind::Number => 1,
        Kind::Switch => 2,
        Kind::Choice(_) => 3,
    };
    let ask = |what| camera::ask(control, what).ok_or(EIO);
    let usual = ask(Ask::Usual)?;
    let limits = match control.kind {
        Kind::Number => [ask(Ask::Lowest)?, ask(Ask::Highest)?, ask(Ask::Step)?.max(1)],
        Kind::Switch => [0, 1, 1],
        Kind::Choice(all) => [all[0].0, all.last().map_or(0, |last| last.0), 1],
    };
    record.clear_from(0);
    record.set(0, control.number);
    record.set(4, kind);
    record.set_text(8, 32, control.name);
    for (index, value) in limits.into_iter().chain([usual]).enumerate() {
        record.set(40 + index * 4, value.cast_unsigned());
    }
    Ok(())
}

fn describe_choice(record: &mut Record) -> Result<(), Errno> {
    let Kind::Choice(all) = known_control(record.get(0))?.kind else { return Err(EINVAL) };
    let wanted = record.get(4).cast_signed();
    let (_, name) = all.iter().find(|(number, _)| *number == wanted).ok_or(EINVAL)?;
    record.clear_from(8);
    record.set_text(8, 32, name);
    Ok(())
}

fn control_value(number: u32) -> Result<i32, Errno> {
    camera::ask(known_control(number)?, Ask::Now).ok_or(EIO)
}

fn on_all_controls(record: &mut Record, run: impl Fn(u32, i32) -> Result<i32, Errno>) -> Result<(), Errno> {
    const MOST: u32 = 64;
    const SIZE: usize = 20;
    const VALUE: usize = 12;
    let (count, start) = (record.get(4), u64::from(record.get(24)) | u64::from(record.get(28)) << 32);
    if count > MOST {
        return Err(EINVAL);
    }
    for index in 0..count {
        let mut bytes = [0; SIZE];
        let place = start.wrapping_add(u64::from(index) * SIZE as u64);
        user::read(place, &mut bytes).then_some(()).ok_or(EFAULT)?;
        let word = |at: usize| bytes[at..].first_chunk().map_or(0, |bytes| u32::from_le_bytes(*bytes));
        record.set(8, index);
        let value = run(word(0), word(VALUE).cast_signed())?;
        user::write(place + VALUE as u64, &value.to_le_bytes()).then_some(()).ok_or(EFAULT)?;
    }
    Ok(())
}

fn set_control(number: u32, value: i32) -> Result<i32, Errno> {
    let control = known_control(number)?;
    let is_known = match control.kind {
        Kind::Number => {
            let limit = |what| camera::ask(control, what).ok_or(EIO);
            (limit(Ask::Lowest)?..=limit(Ask::Highest)?).contains(&value)
        }
        Kind::Switch => (0..=1).contains(&value),
        Kind::Choice(all) => all.iter().any(|(number, _)| *number == value),
    };
    is_known.then_some(()).ok_or(ERANGE)?;
    camera::set(control, value).ok_or(EIO)?;
    Ok(value)
}

pub fn control(a: &Arguments, handle: &Handle, waits: bool) -> Result<(), Errno> {
    const VIDEO: u64 = 0x56;
    let request = a.request();
    if request >> 8 & 0xFF != VIDEO {
        return Err(ENOTTY);
    }
    let mut record = Record::read(a)?;
    match request & 0xFF {
        0 => describe_device(&mut record),
        2 => describe_format(&mut record)?,
        4 => {
            record.check_is_capture(0)?;
            show_setting(&mut record, handle.setting())?;
        }
        5 => choose_format(&mut record, handle, false)?,
        8 => ask_for_buffers(&mut record, handle)?,
        9 => {
            let index = check_buffer(&record)?;
            show_buffer(&mut record, handle, index)?;
        }
        15 => {
            let index = check_buffer(&record)?;
            handle.queue(index)?;
            show_buffer(&mut record, handle, index)?;
        }
        17 => take_picture(&mut record, handle, waits)?,
        18 => return Ok(handle.start()?),
        19 => return Ok(handle.stop()?),
        21 => {
            record.check_is_capture(0)?;
            show_speed(&mut record, handle.setting().interval);
        }
        22 => choose_speed(&mut record, handle)?,
        26 => describe_input(&mut record)?,
        27 => {
            let value = control_value(record.get(0))?;
            record.set(4, value.cast_unsigned());
        }
        28 => _ = set_control(record.get(0), record.get(4).cast_signed())?,
        36 => describe_control(&mut record)?,
        37 => describe_choice(&mut record)?,
        38 => record.set(0, 0),
        39 if record.get(0) == 0 => {}
        39 => return Err(EINVAL),
        64 => choose_format(&mut record, handle, true)?,
        71 => on_all_controls(&mut record, |number, _| control_value(number))?,
        72 => on_all_controls(&mut record, set_control)?,
        74 => describe_size(&mut record)?,
        75 => describe_interval(&mut record)?,
        _ => return Err(ENOTTY),
    }
    record.give_back()
}

pub fn map(a: &Arguments, number: i32, at: At, len: u64) -> Result<u64, Errno> {
    let offset = a.word(5);
    if !offset.is_multiple_of(BUFFER_STEP) {
        return Err(EINVAL);
    }
    let file = on_camera(number, |handle| handle.file((offset / BUFFER_STEP) as usize)).flatten().ok_or(EINVAL)?;
    if len > file.file().info().size.next_multiple_of(crate::memory::PAGE) {
        return Err(EINVAL);
    }
    mappings::map_memory_file(a.process()?, at, file.file(), len, 0, READ | WRITE, Sharing::ToWrite).ok_or(ENOMEM)
}
