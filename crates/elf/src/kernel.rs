use core::ops::Range;

use super::{Invalid, LOADED, half, small};

const HEADER: usize = 52;
const PART_HEADER: usize = 32;
const FIRST_MEGABYTE: u64 = 1 << 20;
const MOST_MEMORY: u64 = 256 << 20;
const MULTIBOOT_2: [u8; 4] = 0xE852_50D6_u32.to_le_bytes();
const MULTIBOOT_WITHIN: usize = 32 << 10;

#[derive(Debug)]
pub struct Kernel<'a> {
    bytes: &'a [u8],
    parts: Range<usize>,
    memory: Range<u64>,
    entry: u32,
}

#[derive(Clone, Copy)]
struct Part {
    kind: u32,
    offset: usize,
    address: u32,
    place: u64,
    size_in_file: usize,
    size: u64,
}

impl Part {
    fn read(bytes: &[u8]) -> Option<Self> {
        Some(Self {
            kind: half(bytes, 0)?,
            offset: half(bytes, 4)? as usize,
            address: half(bytes, 8)?,
            place: half(bytes, 12)?.into(),
            size_in_file: half(bytes, 16)? as usize,
            size: half(bytes, 20)?.into(),
        })
    }

    fn data<'a>(&self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        bytes.get(self.offset..self.offset.checked_add(self.size_in_file)?)
    }

    fn is_right(&self, bytes: &[u8]) -> bool {
        self.data(bytes).is_some_and(|data| data.len() as u64 <= self.size) && self.place >= FIRST_MEGABYTE
    }

    fn place_of(&self, address: u32) -> Option<u32> {
        let inside = address.checked_sub(self.address).filter(|&inside| u64::from(inside) < self.size)?;
        u32::try_from(self.place + u64::from(inside)).ok()
    }
}

fn loaded(bytes: &[u8]) -> impl Iterator<Item = Part> {
    bytes
        .as_chunks::<PART_HEADER>()
        .0
        .iter()
        .filter_map(|part| Part::read(part))
        .filter(|part| part.kind == LOADED && part.size > 0)
}

impl<'a> Kernel<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Invalid> {
        const IS_32_BIT: &[u8] = b"\x7FELF\x01";
        let has_header = bytes.len() >= HEADER && bytes.starts_with(IS_32_BIT);
        let start = &bytes[..bytes.len().min(MULTIBOOT_WITHIN)];
        if !has_header || !start.as_chunks().0.contains(&MULTIBOOT_2) {
            return Err(Invalid);
        }
        Self::read(bytes).ok_or(Invalid)
    }

    fn read(bytes: &'a [u8]) -> Option<Self> {
        let first = half(bytes, 28)? as usize;
        let is_usual = usize::from(small(bytes, 42)?) == PART_HEADER;
        let parts = first..first.checked_add(usize::from(small(bytes, 44)?) * PART_HEADER)?;
        let headers = bytes.get(parts.clone()).filter(|_| is_usual)?;
        loaded(headers).all(|part| part.is_right(bytes)).then_some(())?;
        let start = loaded(headers).map(|part| part.place).min()?;
        let end = loaded(headers).map(|part| part.place + part.size).max()?;
        (end - start <= MOST_MEMORY).then_some(())?;
        let address = half(bytes, 24)?;
        let entry = loaded(headers).find_map(|part| part.place_of(address))?;
        Some(Self { bytes, parts, memory: start..end, entry })
    }

    pub fn memory(&self) -> Range<u64> {
        self.memory.clone()
    }

    pub fn entry(&self) -> u32 {
        self.entry
    }

    /// Everything else in its memory is zero.
    pub fn parts(&self) -> impl Iterator<Item = (u64, &'a [u8])> {
        let headers = self.bytes.get(self.parts.clone()).unwrap_or_default();
        loaded(headers).filter_map(|part| Some((part.place, part.data(self.bytes)?)))
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use std::vec;
    use std::vec::Vec;

    const DATA: usize = 200;
    const PLACE: u32 = 0x10_0000;
    const ADDRESS: u32 = 0x8010_0000;

    fn put(bytes: &mut [u8], at: usize, value: u32) {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn file() -> Vec<u8> {
        let mut bytes = vec![0; DATA + 64];
        bytes[..5].copy_from_slice(b"\x7FELF\x01");
        put(&mut bytes, 24, ADDRESS + 14);
        put(&mut bytes, 28, HEADER as u32);
        bytes[42..46].copy_from_slice(&[PART_HEADER as u8, 0, 2, 0]);
        for (at, value) in [LOADED, DATA as u32, ADDRESS, PLACE, 64, 0x5000].into_iter().enumerate() {
            put(&mut bytes, HEADER + at * 4, value);
        }
        bytes[DATA..DATA + 4].copy_from_slice(&MULTIBOOT_2);
        bytes[DATA + 14] = 0xAB;
        bytes
    }

    #[test]
    fn a_kernel_says_where_it_goes() {
        let bytes = file();
        let kernel = Kernel::parse(&bytes).expect("a kernel");
        assert_eq!(kernel.memory(), 0x10_0000..0x10_5000);
        assert_eq!(kernel.entry(), PLACE + 14);
        let parts: Vec<_> = kernel.parts().collect();
        assert_eq!(parts, [(PLACE.into(), &bytes[DATA..])]);
    }

    #[test]
    fn what_is_not_a_whole_kernel_is_refused() {
        let is_refused = |change: &dyn Fn(&mut Vec<u8>)| {
            let mut bytes = file();
            change(&mut bytes);
            Kernel::parse(&bytes).is_err()
        };
        assert!(!is_refused(&|_| {}));
        assert!(is_refused(&|bytes| bytes.truncate(DATA + 63)), "cut off");
        assert!(is_refused(&|bytes| bytes.clear()), "empty");
        assert!(is_refused(&|bytes| bytes[4] = 2), "64 bits");
        assert!(is_refused(&|bytes| bytes[DATA] = 0), "no header for boot loaders");
        assert!(is_refused(&|bytes| put(bytes, 24, ADDRESS + 0x5000)), "starts outside");
        assert!(is_refused(&|bytes| put(bytes, HEADER + 12, 0x1000)), "into the first megabyte");
        assert!(is_refused(&|bytes| put(bytes, HEADER + 20, 63)), "less memory than data");
        assert!(is_refused(&|bytes| put(bytes, HEADER + 20, u32::MAX)), "too large");
        assert!(is_refused(&|bytes| put(bytes, HEADER + 4, u32::MAX)), "data outside of the file");
        assert!(is_refused(&|bytes| put(bytes, 28, u32::MAX)), "headers outside of the file");
    }
}
