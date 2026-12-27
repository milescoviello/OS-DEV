use alloc::vec::Vec;
use core::sync::atomic::{Ordering::*, fence};

use super::{COMMAND, ENDS, Ehci, STATUS};
use crate::memory::PAGE;
use crate::shared::Buffer;
use crate::usb::Target;

const FRAME_NUMBER: usize = 0x0C;
const PERIODIC_LIST: usize = 0x14;
const USES_PERIODIC_LIST: u32 = 1 << 4;
const HAS_PERIODIC_LIST: u32 = 1 << 14;

const FRAMES: usize = 1024;
const ITEMS: usize = 64;
const ITEM: usize = 128;
const PARTS: usize = 8;
const PAGES: usize = 7;
const MOST_IN_PART: usize = 3 * 1024;

const PART: usize = 0x04;
const PLACES: usize = 0x24;

const IS_ACTIVE: u32 = 1 << 31;
const HAS_FAILED: u32 = 7 << 28;
const LENGTH: u32 = 0xFFF;
const FROM_DEVICE: u32 = 1 << 11;

/// The controller fills one item in each millisecond, so what arrived has to be taken before it comes around again.
pub struct Ring {
    list: Buffer,
    items: Buffer,
    data: Vec<Buffer>,
    next: usize,
    part: usize,
}

pub enum Part<'a> {
    Data(&'a [u8]),
    Lost,
}

fn word_for(part: usize, len: usize) -> u32 {
    let start = part * len;
    let (page, offset) = (start / PAGE as usize, start % PAGE as usize);
    IS_ACTIVE | (len as u32) << 16 | (page as u32) << 12 | offset as u32
}

impl Ring {
    pub fn new() -> Option<Self> {
        let mut data = Vec::new();
        data.try_reserve_exact(ITEMS).ok()?;
        for _ in 0..ITEMS {
            data.push(Buffer::new(PAGES * PAGE as usize)?);
        }
        let (list, items) = (Buffer::new(FRAMES * 4)?, Buffer::new(ITEMS * ITEM)?);
        let is_low = data.iter().chain([&list, &items]).all(Buffer::is_below_4_gib);
        is_low.then_some(Self { list, items, data, next: 0, part: 0 })
    }

    fn hand_over(&self, index: usize) {
        for part in 0..PARTS {
            self.items.write(index * ITEM + PART + part * 4, word_for(part, self.part));
        }
    }

    pub fn start(&mut self, host: &mut Ehci, target: Target, endpoint: u8, packet: u16, packets: u8) -> Option<()> {
        self.part = usize::from(packet) * usize::from(packets);
        if self.part == 0 || self.part > MOST_IN_PART {
            return None;
        }
        let notes =
            [u32::from(endpoint) << 8 | u32::from(target.address), FROM_DEVICE | u32::from(packet), u32::from(packets)];
        for (index, data) in self.data.iter().enumerate() {
            self.items.write(index * ITEM, ENDS);
            for page in 0..PAGES {
                let note = notes.get(page).copied().unwrap_or(0);
                let place = data.address() as u32 + (page * PAGE as usize) as u32;
                self.items.write(index * ITEM + PLACES + page * 4, place | note);
            }
            self.hand_over(index);
        }
        for frame in 0..FRAMES {
            self.list.write(frame * 4, self.items.address() as u32 + (frame % ITEMS * ITEM) as u32);
        }
        fence(Release);
        host.write(PERIODIC_LIST, self.list.address() as u32);
        host.write(COMMAND, host.read(COMMAND) | USES_PERIODIC_LIST);
        host.wait_for(STATUS, HAS_PERIODIC_LIST, true, 100)?;
        self.next = Self::now(host);
        Some(())
    }

    fn now(host: &Ehci) -> usize {
        (host.read(FRAME_NUMBER) >> 3) as usize % ITEMS
    }

    pub fn take(&mut self, host: &Ehci, mut each: impl FnMut(Part)) {
        let mut bytes = [0; MOST_IN_PART];
        let now = Self::now(host);
        while self.next != now {
            for part in 0..PARTS {
                let state: u32 = self.items.read(self.next * ITEM + PART + part * 4);
                fence(Acquire);
                let len = ((state >> 16 & LENGTH) as usize).min(self.part);
                if state & (IS_ACTIVE | HAS_FAILED) != 0 {
                    each(Part::Lost);
                } else if len > 0 {
                    self.data[self.next].copy_to(part * self.part, &mut bytes[..len]);
                    each(Part::Data(&bytes[..len]));
                }
            }
            self.hand_over(self.next);
            self.next = (self.next + 1) % ITEMS;
        }
    }

    pub fn stop(&self, host: &mut Ehci) {
        host.write(COMMAND, host.read(COMMAND) & !USES_PERIODIC_LIST);
        host.wait_for(STATUS, HAS_PERIODIC_LIST, false, 100);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_has_its_own_place_in_the_pages_of_an_item() {
        for len in [1, 192, 1280, 2976, MOST_IN_PART] {
            for part in 0..PARTS {
                let word = word_for(part, len);
                let (page, offset) = ((word >> 12 & 7) as usize, (word & 0xFFF) as usize);
                assert_eq!(page * PAGE as usize + offset, part * len);
                assert!(part * len + len <= PAGES * PAGE as usize && page + 1 < PAGES);
                assert_eq!((word >> 16 & LENGTH) as usize, len);
                assert!(word & IS_ACTIVE != 0);
            }
        }
    }
}
