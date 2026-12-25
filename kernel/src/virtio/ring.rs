use core::ops::Range;
use core::sync::atomic::{Ordering::*, fence};

use crate::shared::Buffer;

const DESCRIPTOR: usize = 16;
const HEADER: usize = 4;
const USED_ENTRY: usize = 8;
const USED_ALIGN: usize = 4096;
const HAS_NEXT: u16 = 1;
const DEVICE_WRITES: u16 = 2;

pub struct Part {
    address: u64,
    len: u32,
    flags: u16,
}

impl Part {
    fn new(buffer: &Buffer, range: Range<usize>, flags: u16) -> Self {
        assert!(range.start <= range.end && range.end <= buffer.len());
        Self { address: buffer.address() + range.start as u64, len: range.len() as u32, flags }
    }

    pub fn to_device(buffer: &Buffer, range: Range<usize>) -> Self {
        Self::new(buffer, range, 0)
    }

    pub fn from_device(buffer: &Buffer, range: Range<usize>) -> Self {
        Self::new(buffer, range, DEVICE_WRITES)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Finished {
    pub first: u32,
    pub len: u32,
}

pub struct Ring {
    memory: Buffer,
    size: u16,
    offered: u16,
    seen: u16,
}

impl Ring {
    pub fn new(size: u16) -> Option<Self> {
        let used = Self::used(size);
        let memory = Buffer::new(used + HEADER + usize::from(size) * USED_ENTRY)?;
        Some(Self { memory, size, offered: 0, seen: 0 })
    }

    fn available(size: u16) -> usize {
        usize::from(size) * DESCRIPTOR
    }

    fn used(size: u16) -> usize {
        (Self::available(size) + HEADER + usize::from(size) * size_of::<u16>()).next_multiple_of(USED_ALIGN)
    }

    pub fn address(&self) -> u64 {
        self.memory.address()
    }

    /// Newer devices are told where each of the three tables is.
    pub fn addresses(&self) -> [u64; 3] {
        [0, Self::available(self.size), Self::used(self.size)].map(|offset| self.address() + offset as u64)
    }

    /// The device must be done with the descriptors from `first` on.
    pub fn offer(&mut self, first: u16, parts: &[Part]) {
        assert!(!parts.is_empty() && usize::from(first) + parts.len() <= usize::from(self.size));
        let last = first + parts.len() as u16 - 1;
        for (slot, part) in (first..=last).zip(parts) {
            let at = usize::from(slot) * DESCRIPTOR;
            let (flags, next) = if slot == last { (part.flags, 0) } else { (part.flags | HAS_NEXT, slot + 1) };
            self.memory.write(at, part.address);
            self.memory.write(at + 8, part.len);
            self.memory.write(at + 12, flags);
            self.memory.write(at + 14, next);
        }
        let available = Self::available(self.size);
        self.memory.write(available + HEADER + usize::from(self.offered % self.size) * size_of::<u16>(), first);
        self.offered = self.offered.wrapping_add(1);
        fence(Release);
        self.memory.write(available + 2, self.offered);
    }

    pub fn finished(&mut self) -> Option<Finished> {
        let used = Self::used(self.size);
        if self.memory.read::<u16>(used + 2) == self.seen {
            return None;
        }
        fence(Acquire);
        let entry = used + HEADER + usize::from(self.seen % self.size) * USED_ENTRY;
        self.seen = self.seen.wrapping_add(1);
        Some(Finished { first: self.memory.read(entry), len: self.memory.read(entry + 4) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer_as_device(ring: &Ring, turn: u16) -> (u64, Vec<(u64, u32, bool)>) {
        let (memory, available, used) = (&ring.memory, Ring::available(ring.size), Ring::used(ring.size));
        assert_eq!(memory.read::<u16>(available + 2), turn.wrapping_add(1));
        let first: u16 = memory.read(available + HEADER + usize::from(turn % ring.size) * 2);
        let (mut slot, mut parts, mut total) = (first, Vec::new(), 0);
        loop {
            let at = usize::from(slot) * DESCRIPTOR;
            let (len, flags): (u32, u16) = (memory.read(at + 8), memory.read(at + 12));
            parts.push((memory.read(at), len, flags & DEVICE_WRITES != 0));
            total += len;
            if flags & HAS_NEXT == 0 {
                break;
            }
            slot = memory.read(at + 14);
        }
        let entry = used + HEADER + usize::from(turn % ring.size) * USED_ENTRY;
        memory.write(entry, u32::from(first));
        memory.write(entry + 4, total);
        memory.write(used + 2, turn.wrapping_add(1));
        (first.into(), parts)
    }

    #[test]
    fn requests_go_round_the_ring_until_its_counters_wrap() {
        let mut ring = Ring::new(8).unwrap();
        let data = Buffer::new(100).unwrap();
        for turn in 0..=u16::MAX {
            let first = turn % 6;
            assert_eq!(ring.finished(), None);
            ring.offer(first, &[Part::to_device(&data, 0..16), Part::from_device(&data, 16..99)]);
            let parts = vec![(data.address(), 16, false), (data.address() + 16, 83, true)];
            assert_eq!(answer_as_device(&ring, turn), (first.into(), parts));
            assert_eq!(ring.finished(), Some(Finished { first: first.into(), len: 99 }));
        }
        assert_eq!((ring.offered, ring.seen), (0, 0));
    }

    #[test]
    fn the_tables_are_where_the_device_expects_them() {
        assert_eq!([8, 128, 256].map(Ring::available), [128, 2048, 4096]);
        assert_eq!([8, 128, 256].map(Ring::used), [4096, 4096, 8192]);
    }
}
