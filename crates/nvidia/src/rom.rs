use alloc::vec::Vec;

use crate::registers::{Registers, say};

const SIZE: u32 = 0x4_0000;
const WINDOW: u32 = 0x30_0000;
const DISPLAY_STATE: u32 = 0x02_1C04;
const COPY_IN_MEMORY: u32 = 0x61_9F04;
const COPY_IS_ENABLED: u32 = 1 << 3;
const COPY_PLACE: u32 = 3;
const IN_VIDEO_MEMORY: u32 = 1;
const MEMORY_PAGE: u32 = 0x00_1700;
const MEMORY: u32 = 0x70_0000;
const DEFAULT_COPY: u32 = 0xF;

const SIGNATURES: [u32; 3] = [0xAA55, 0xBB77, 0x4E56];
const HEADERS: [&[u8]; 3] = [b"PCIR", b"NPDS", b"RGIS"];
const HEADER: u32 = 0x18;
const MOST_IMAGES: u32 = 8;
const DATA_IMAGE: u8 = 0xE0;
const LAST_KIND: u8 = 0x70;
const IS_LAST: u8 = 0x80;

fn number(bytes: &[u8], at: u32, len: usize) -> Option<u32> {
    let bytes = bytes.get(at as usize..)?.get(..len)?;
    Some(bytes.iter().rev().fold(0, |value, &byte| value << 8 | u32::from(byte)))
}

struct Image {
    size: u32,
    kind: u8,
    is_last: bool,
}

impl Image {
    fn read(bytes: &[u8], at: u32) -> Option<Self> {
        SIGNATURES.contains(&number(bytes, at, 2)?).then_some(())?;
        let header = at + number(bytes, at + HEADER, 2)?;
        let text = bytes.get(header as usize..)?;
        HEADERS.iter().any(|name| text.starts_with(name)).then_some(())?;
        let kind = *text.get(0x14)?;
        let (mut blocks, mut flags) = (number(text, 0x10, 2)?, *text.get(0x15)?);
        let extension = (header + number(text, 0x0A, 2)?).next_multiple_of(16);
        if let Some(extension) =
            bytes.get(extension as usize..).filter(|text| kind != LAST_KIND && text.starts_with(b"NPDE"))
        {
            (blocks, flags) = (number(extension, 0x08, 2)?, *extension.get(0x0A)?);
        }
        Some(Self { size: blocks * 512, kind, is_last: kind == LAST_KIND || flags & IS_LAST != 0 })
    }
}

pub struct Table {
    pub version: u8,
    pub len: u32,
    pub at: u32,
}

pub struct Tables {
    pub scripts: u32,
    pub power: Option<Table>,
}

/// A pointer in the ROM counts as if the image with the data followed the first image directly. Other images can lie
/// between the two.
pub struct Rom {
    bytes: Vec<u8>,
    first_image: u32,
    data_image: u32,
}

impl Rom {
    pub fn new(bytes: Vec<u8>) -> Self {
        let mut rom = Self { bytes, first_image: 0, data_image: 0 };
        let mut at = 0;
        for index in 0..MOST_IMAGES {
            let Some(image) = Image::read(&rom.bytes, at) else { break };
            if index == 0 {
                rom.first_image = image.size;
            } else if image.kind == DATA_IMAGE && rom.data_image == 0 {
                rom.data_image = at;
            }
            if image.is_last || image.size == 0 {
                break;
            }
            at += image.size;
        }
        rom
    }

    pub fn len(&self) -> u32 {
        self.bytes.len() as u32
    }

    fn place(&self, pointer: u32) -> u32 {
        match pointer.checked_sub(self.first_image) {
            Some(offset) if self.first_image != 0 && self.data_image != 0 => self.data_image.wrapping_add(offset),
            _ => pointer,
        }
    }

    pub fn is_inside(&self, end: u32) -> bool {
        self.place(end) <= self.len()
    }

    pub fn byte(&self, at: u32) -> u8 {
        self.bytes.get(self.place(at) as usize).copied().unwrap_or(0)
    }

    pub fn half(&self, at: u32) -> u32 {
        number(&self.bytes, self.place(at), 2).unwrap_or(0)
    }

    pub fn word(&self, at: u32) -> u32 {
        number(&self.bytes, self.place(at), 4).unwrap_or(0)
    }

    pub fn words(&self, at: u32, bytes: u32) -> impl Iterator<Item = u32> {
        (0..bytes).step_by(4).map(move |offset| self.word(at.wrapping_add(offset)))
    }

    pub fn tables(&self) -> Option<Tables> {
        let start = self.bytes.windows(5).position(|text| text == b"\xFF\xB8BIT")?;
        let [header, entry_size, count] = *self.bytes.get(start + 8..)?.first_chunk()?;
        let entries = self.bytes.get(start + usize::from(header)..)?;
        let entries = entries.get(..usize::from(entry_size) * usize::from(count)).filter(|_| entry_size >= 6)?;
        let entries = entries.chunks_exact(entry_size.into());
        let names = entries.clone().filter(|entry| entry[0].is_ascii_alphabetic()).count();
        if names * 2 < usize::from(count) {
            return None;
        }
        let find = |name: u8| {
            let entry = entries.clone().rfind(|entry| entry[0] == name)?;
            Some(Table { version: entry[1], len: number(entry, 2, 2)?, at: number(entry, 4, 2)? })
                .filter(|table| table.at != 0)
        };
        Some(Tables { scripts: find(b'I')?.at, power: find(b'p') })
    }
}

fn ids(rom: &[u8]) -> Option<u32> {
    rom.starts_with(&[0x55, 0xAA]).then_some(())?;
    let header = rom.get(number(rom, HEADER, 2)? as usize..)?;
    number(header, 4, 4).filter(|_| header.starts_with(b"PCIR"))
}

fn copy(registers: &mut Registers, from: u32) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(SIZE as usize).ok()?;
    for offset in (0..SIZE).step_by(4) {
        bytes.extend_from_slice(&registers.read(from + offset).to_le_bytes());
    }
    Some(bytes)
}

/// The card keeps a copy of its ROM in video memory after it has started.
fn read_from_memory(registers: &mut Registers) -> Option<Vec<u8>> {
    if registers.read(DISPLAY_STATE) & 1 != 0 {
        return None;
    }
    let place = registers.read(COPY_IN_MEMORY);
    if place & (COPY_IS_ENABLED | COPY_PLACE) != COPY_IS_ENABLED | IN_VIDEO_MEMORY {
        return None;
    }
    let before = registers.read(MEMORY_PAGE);
    let page = Some(place >> 8).filter(|&page| page != 0).unwrap_or(before.wrapping_add(DEFAULT_COPY));
    registers.card.write(MEMORY_PAGE, page);
    let bytes = copy(registers, MEMORY);
    registers.card.write(MEMORY_PAGE, before);
    bytes.filter(|bytes| bytes.starts_with(&[0x55, 0xAA]))
}

pub fn read(registers: &mut Registers, wanted: u32) -> Option<Rom> {
    let shadow = registers.card.replace_rom_shadow(false);
    let bytes = copy(registers, WINDOW);
    registers.card.replace_rom_shadow(shadow);
    let bytes = bytes?;
    let found = ids(&bytes);
    if found != Some(wanted) {
        say!(registers, "the ROM is not this card's: {found:x?} instead of {wanted:x}");
        return None;
    }
    Some(Rom::new(read_from_memory(registers).unwrap_or(bytes)))
}
