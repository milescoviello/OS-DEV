use super::super::Arguments;
use super::super::errors::*;
use super::{INFO_SIZE, Record, info};
use crate::audio::{self, volume};
use crate::user;

const PROTOCOL: i32 = 2 << 16 | 8;
const CARD_SIZE: usize = 376;
const LIST_SIZE: usize = 80;
const ELEMENT_INFO_SIZE: usize = 272;
const ELEMENT_VALUE_SIZE: usize = 1224;
const ID_SIZE: usize = 64;

const GET_PROTOCOL: u64 = 0x8004_5500;
const GET_CARD: u64 = 0x8178_5501;
const LIST_ELEMENTS: u64 = 0xC050_5510;
const GET_ELEMENT: u64 = 0xC110_5511;
const READ_ELEMENT: u64 = 0xC4C8_5512;
const WRITE_ELEMENT: u64 = 0xC4C8_5513;
const SUBSCRIBE: u64 = 0xC004_5516;
const NEXT_HARDWARE: u64 = 0xC004_5520;
const NEXT_PCM: u64 = 0x8004_5530;
const GET_PCM: u64 = 0xC120_5531;
const PREFER_PCM: u64 = 0x4004_5532;
const NEXT_MIDI: u64 = 0xC004_5540;

const NAME_AT: usize = 16;
const VALUE_AT: usize = 72;

#[derive(Clone, Copy)]
enum Element {
    Volume = 1,
    Switch,
}

const ELEMENTS: [Element; 2] = [Element::Volume, Element::Switch];

impl Element {
    const fn name(self) -> &'static [u8] {
        match self {
            Self::Volume => b"Master Playback Volume",
            Self::Switch => b"Master Playback Switch",
        }
    }

    fn find<const SIZE: usize>(record: &Record<SIZE>) -> Result<Self, Errno> {
        let number = record.get_number(0);
        let name = record.0[NAME_AT..ID_SIZE - 4].split(|&byte| byte == 0).next().unwrap_or_default();
        let is_it = |element: &Self| if number != 0 { *element as u32 == number } else { element.name() == name };
        ELEMENTS.into_iter().find(is_it).ok_or(ENOENT)
    }

    fn put_id<const SIZE: usize>(self, record: &mut Record<SIZE>, at: usize) {
        const OF_MIXER: u32 = 2;
        record.0[at..at + ID_SIZE].fill(0);
        record.number(at, self as u32).number(at + 4, OF_MIXER).put(at + NAME_AT, self.name());
    }

    fn value(self) -> u64 {
        match self {
            Self::Volume => volume::get().into(),
            Self::Switch => (!volume::is_muted()).into(),
        }
    }

    fn set(self, value: u64) -> Result<bool, Errno> {
        let before = self.value();
        match self {
            Self::Volume if value > volume::LOUDEST.into() => return Err(EINVAL),
            Self::Volume => volume::set(value as u8),
            Self::Switch => volume::mute(value == 0),
        }
        Ok(self.value() != before)
    }
}

fn card() -> [u8; CARD_SIZE] {
    let mut card = Record::new();
    let name = audio::name().as_bytes();
    card.put(8, b"OSDEV").put(24, b"OS-DEV").put(40, name).put(72, name).put(168, name);
    card.0
}

fn list(a: &Arguments) -> Result<(), Errno> {
    let mut list = Record::<LIST_SIZE>(a.read(2)?);
    let (offset, room, address) = (list.get_number(0) as usize, list.get_number(4) as usize, list.get_long(16));
    let mut used = 0;
    for (at, element) in ELEMENTS.into_iter().skip(offset).take(room).enumerate() {
        let mut id = Record::<ID_SIZE>::new();
        element.put_id(&mut id, 0);
        let place = address.checked_add((at * ID_SIZE) as u64).ok_or(EFAULT)?;
        user::write(place, &id.0).then_some(()).ok_or(EFAULT)?;
        used += 1;
    }
    a.write(2, list.number(8, used).number(12, ELEMENTS.len() as u32).0)
}

fn describe(a: &Arguments) -> Result<(), Errno> {
    const IS_SWITCH: u32 = 1;
    const IS_NUMBER: u32 = 2;
    const READ_AND_WRITTEN_BY_ALL: u32 = 0b111;
    let mut info = Record::<ELEMENT_INFO_SIZE>(a.read(2)?);
    let element = Element::find(&info)?;
    let (kind, most) = match element {
        Element::Volume => (IS_NUMBER, volume::LOUDEST),
        Element::Switch => (IS_SWITCH, 1),
    };
    element.put_id(&mut info, 0);
    info.number(64, kind).number(68, READ_AND_WRITTEN_BY_ALL).number(72, 1).number(76, u32::MAX);
    info.long(80, 0).long(88, most.into()).long(96, 1);
    a.write(2, info.0)
}

fn exchange(a: &Arguments, is_new: bool) -> Result<i32, Errno> {
    let mut value = Record::<ELEMENT_VALUE_SIZE>(a.read(2)?);
    let element = Element::find(&value)?;
    let has_changed = if is_new { element.set(value.get_long(VALUE_AT))? } else { false };
    element.put_id(&mut value, 0);
    a.write(2, value.long(VALUE_AT, element.value()).0)?;
    Ok(has_changed.into())
}

/// Both directions belong to the device 0. With -1 a program asks for the first one, and gets -1 after the last.
fn next(a: &Arguments, has_any: bool) -> Result<(), Errno> {
    let before = a.read::<i32>(2)?;
    a.write(2, if before < 0 && has_any { 0 } else { -1i32 })
}

pub fn control(a: &Arguments) -> Result<i32, Errno> {
    match a.word(1) {
        GET_PROTOCOL => a.write(2, PROTOCOL)?,
        GET_CARD => a.write(2, card())?,
        LIST_ELEMENTS => list(a)?,
        GET_ELEMENT => describe(a)?,
        READ_ELEMENT => return exchange(a, false),
        WRITE_ELEMENT => return exchange(a, true),
        SUBSCRIBE | PREFER_PCM => {}
        NEXT_PCM => next(a, true)?,
        NEXT_HARDWARE | NEXT_MIDI => next(a, false)?,
        GET_PCM => {
            let asked = Record::<INFO_SIZE>(a.read(2)?);
            let records = asked.get_number(8) == 1;
            if asked.get_number(0) != 0 || records && !audio::can_record() {
                return Err(ENOENT);
            }
            a.write(2, info(records))?;
        }
        _ => return Err(ENOTTY),
    }
    Ok(0)
}
