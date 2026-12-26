#![no_std]
#![forbid(unsafe_code)]

use core::ops::Range;

pub mod kernel;
pub mod library;

const HEADER: usize = 64;
const PART_HEADER: usize = 56;
const RELOCATION: usize = 24;
const TAG: usize = 16;

const LOADED: u32 = 1;
const DYNAMIC: u32 = 2;
const INTERPRETER: u32 = 3;

const CAN_MOVE: u16 = 3;

const PAGE: u64 = 4096;
/// The dynamic linker and what programs map come after this.
pub const END_OF_PROGRAMS: u64 = 0xC000_0000;
/// Where a program goes that runs at any address.
pub const USUAL_BASE: u64 = 0x4000_0000;
/// Clear of the program, its heap and its stack.
pub const LINKER_BASE: u64 = 0xB000_0000;

pub const EXECUTE: u32 = 1;
pub const WRITE: u32 = 2;
pub const READ: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invalid;

/// `bytes` can be only the start of the file, as long as it holds the headers.
#[derive(Clone, Copy, Debug)]
pub struct Image<'a> {
    bytes: &'a [u8],
    file_size: u64,
    entry: u64,
    first_part: u64,
    part_size: u16,
    parts: u16,
    can_move: bool,
}

/// Behind the `size_in_file` bytes the memory is zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub address: u64,
    pub size: u64,
    pub offset: u64,
    pub size_in_file: u64,
    pub access: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Relocation {
    pub address: u64,
    pub value: u64,
}

#[derive(Clone, Copy)]
struct Part {
    kind: u32,
    access: u32,
    offset: u64,
    address: u64,
    size_in_file: u64,
    size: u64,
}

fn number(bytes: &[u8], at: usize) -> Option<u64> {
    bytes.get(at..)?.first_chunk().map(|bytes| u64::from_le_bytes(*bytes))
}

fn half(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..)?.first_chunk().map(|bytes| u32::from_le_bytes(*bytes))
}

fn small(bytes: &[u8], at: usize) -> Option<u16> {
    bytes.get(at..)?.first_chunk().map(|bytes| u16::from_le_bytes(*bytes))
}

impl Part {
    fn read(bytes: &[u8]) -> Option<Self> {
        Some(Self {
            kind: half(bytes, 0)?,
            access: half(bytes, 4)?,
            offset: number(bytes, 8)?,
            address: number(bytes, 16)?,
            size_in_file: number(bytes, 32)?,
            size: number(bytes, 40)?,
        })
    }

    fn segment(&self, base: u64, file_size: u64) -> Result<Segment, Invalid> {
        let address = base.checked_add(self.address).filter(|&address| address >= PAGE).ok_or(Invalid)?;
        let is_in_file = self.offset.checked_add(self.size_in_file).is_some_and(|end| end <= file_size);
        let is_in_range = address.checked_add(self.size).is_some_and(|end| end <= END_OF_PROGRAMS);
        if !is_in_file || !is_in_range || self.size < self.size_in_file {
            return Err(Invalid);
        }
        let access = self.access & (READ | WRITE | EXECUTE);
        Ok(Segment { address, size: self.size, offset: self.offset, size_in_file: self.size_in_file, access })
    }
}

impl Segment {
    pub fn pages(&self) -> Range<u64> {
        self.address & !(PAGE - 1)..(self.address + self.size).next_multiple_of(PAGE)
    }

    /// The last of these pages can end in zeros.
    pub fn pages_with_data(&self) -> Range<u64> {
        let start = self.address & !(PAGE - 1);
        if self.size_in_file == 0 {
            return start..start;
        }
        start..(self.address + self.size_in_file).next_multiple_of(PAGE)
    }
}

impl<'a> Image<'a> {
    pub fn parse(bytes: &'a [u8], file_size: u64) -> Result<Self, Invalid> {
        let read = || {
            (bytes.len() >= HEADER && bytes.starts_with(b"\x7FELF")).then_some(())?;
            Some(Self {
                bytes,
                file_size,
                entry: number(bytes, 24)?,
                first_part: number(bytes, 32)?,
                part_size: small(bytes, 54)?,
                parts: small(bytes, 56)?,
                can_move: small(bytes, 16)? == CAN_MOVE,
            })
        };
        let image = read().ok_or(Invalid)?;
        let is_whole =
            usize::from(image.part_size) >= PART_HEADER && image.end_of_headers() <= Some(bytes.len() as u64);
        if is_whole && image.end_of_headers().is_some() { Ok(image) } else { Err(Invalid) }
    }

    fn end_of_headers(&self) -> Option<u64> {
        self.first_part.checked_add(u64::from(self.parts) * u64::from(self.part_size))
    }

    pub fn headers(&self, base: u64) -> u64 {
        let inside = |part: &Part| self.first_part.checked_sub(part.offset).filter(|&at| at < part.size_in_file);
        let mut loaded = self.parts().filter(|part| part.kind == LOADED);
        let address = loaded.find_map(|part| Some(part.address.wrapping_add(inside(&part)?)));
        base.wrapping_add(address.unwrap_or(self.first_part))
    }

    pub fn header_size(&self) -> u16 {
        self.part_size
    }

    pub fn header_count(&self) -> u16 {
        self.parts
    }

    fn parts(&self) -> impl Iterator<Item = Part> {
        let headers = self.bytes.get(self.first_part as usize..).unwrap_or_default();
        headers.chunks(usize::from(self.part_size)).take(usize::from(self.parts)).filter_map(Part::read)
    }

    pub fn usual_base(&self) -> u64 {
        if self.can_move { USUAL_BASE } else { 0 }
    }

    pub fn entry(&self, base: u64) -> u64 {
        base.wrapping_add(self.entry)
    }

    /// One bad segment makes the whole program useless, so a caller stops at the first error.
    pub fn segments(&self, base: u64) -> impl Iterator<Item = Result<Segment, Invalid>> {
        let file_size = self.file_size;
        self.parts().filter(|part| part.kind == LOADED).map(move |part| part.segment(base, file_size))
    }

    /// How much of the file belongs to the program, whatever follows it.
    pub fn stored_size(&self) -> u64 {
        let segments = self.segments(0).flatten();
        let end = segments.map(|segment| segment.offset + segment.size_in_file).max().unwrap_or(0);
        end.max(self.end_of_headers().unwrap_or(0)).min(self.file_size)
    }

    fn stored(&self, offset: u64, len: u64) -> Option<&'a [u8]> {
        let start = usize::try_from(offset).ok()?;
        self.bytes.get(start..start.checked_add(usize::try_from(len).ok()?)?)
    }

    pub fn interpreter(&self) -> Option<&'a [u8]> {
        let part = self.parts().find(|part| part.kind == INTERPRETER)?;
        let path = self.stored(part.offset, part.size_in_file)?;
        path.split(|&byte| byte == 0).next().filter(|path| !path.is_empty())
    }

    /// The bytes that the file has for an address, which for some of them can end early.
    fn stored_at(&self, address: u64, len: u64) -> Option<&'a [u8]> {
        let inside = |part: &Part| address.checked_sub(part.address).filter(|&at| at < part.size_in_file).is_some();
        let part = self.parts().find(|part| part.kind == LOADED && inside(part))?;
        let at = address - part.address;
        self.stored(part.offset.checked_add(at)?, len.min(part.size_in_file - at))
    }

    fn relocation_table(&self) -> Option<&'a [u8]> {
        const TABLE: u64 = 7;
        const TABLE_SIZE: u64 = 8;
        let part = self.parts().find(|part| part.kind == DYNAMIC)?;
        let tags = self.stored_at(part.address, part.size)?;
        let find = |wanted| {
            let tags = tags.as_chunks::<TAG>().0.iter().map(|tag| (number(tag, 0), number(tag, 8)));
            tags.take_while(|(tag, _)| *tag != Some(0)).find(|(tag, _)| *tag == Some(wanted))?.1
        };
        self.stored_at(find(TABLE)?, find(TABLE_SIZE)?)
    }

    /// Only for programs without a dynamic linker, which would do this itself.
    pub fn relocations(&self, base: u64) -> impl Iterator<Item = Relocation> {
        const ADD_BASE: u32 = 8;
        let table = if self.can_move { self.relocation_table() } else { None }.unwrap_or_default();
        table.as_chunks::<RELOCATION>().0.iter().filter_map(move |entry| {
            let is_wanted = half(entry, 8)? == ADD_BASE;
            is_wanted.then_some(())?;
            Some(Relocation {
                address: base.checked_add(number(entry, 0)?)?,
                value: base.wrapping_add(number(entry, 16)?),
            })
        })
    }
}

#[cfg(test)]
mod tests;
