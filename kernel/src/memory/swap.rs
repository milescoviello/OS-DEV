use alloc::boxed::Box;
use alloc::vec::Vec;
use core::fmt::{self, Write};

use super::frames::Frame;
use super::{PAGE, window};
use crate::lock::Lock;
use crate::storage::ScratchDisk;
use crate::{compress, log};

const SLOTS: usize = 8192;
const SECTORS_PER_PAGE: usize = PAGE as usize / disk::SECTOR;
const SECTORS: u64 = SLOTS as u64 * SECTORS_PER_PAGE as u64;
const ROOM_BEFORE: u64 = 4096;
const START_ON_UNSIZED_DISK: u64 = 200_000;

type Page = [u8; PAGE as usize];

enum Slot {
    Free,
    Zero,
    Packed(Box<[u8]>),
    Whole(Box<[u8]>),
    OnDisk,
}

impl Slot {
    fn pack(page: &Page) -> Option<Self> {
        if page.iter().all(|&byte| byte == 0) { Some(Self::Zero) } else { pack(page).map(Self::Packed) }
    }

    fn unpack(&self, page: &mut Page) -> Option<()> {
        match self {
            Self::Free | Self::OnDisk => return None,
            Self::Zero => page.fill(0),
            Self::Whole(bytes) => page.copy_from_slice(bytes),
            Self::Packed(bytes) => {
                let len = codec::inflate::inflate(bytes, page)?;
                (len == page.len()).then_some(())?;
            }
        }
        Some(())
    }
}

#[derive(Clone, Copy)]
struct Disk {
    disk: ScratchDisk,
    start: u64,
}

impl Disk {
    fn find() -> Option<Self> {
        ScratchDisk::all().find_map(|disk| {
            let start = match disk.sectors() {
                None => START_ON_UNSIZED_DISK,
                Some(sectors) if sectors >= SECTORS + ROOM_BEFORE => sectors - SECTORS,
                Some(_) => return None,
            };
            Some(Self { disk, start })
        })
    }

    fn sector(self, slot: usize) -> u64 {
        self.start + (slot * SECTORS_PER_PAGE) as u64
    }

    fn read(self, slot: usize, page: &mut Page) -> Option<()> {
        self.disk.read(self.sector(slot), page)
    }

    fn write(self, slot: usize, page: &Page) -> Option<()> {
        self.disk.write(self.sector(slot), page)
    }
}

struct Swap {
    slots: Vec<Slot>,
    disk: Option<Disk>,
    pages_out: u64,
    pages_in: u64,
}

static SWAP: Lock<Swap> = Lock::new(Swap { slots: Vec::new(), disk: None, pages_out: 0, pages_in: 0 });

fn copy(bytes: &[u8]) -> Option<Box<[u8]>> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(bytes.len()).ok()?;
    copy.extend_from_slice(bytes);
    Some(copy.into_boxed_slice())
}

fn pack(page: &Page) -> Option<Box<[u8]>> {
    let mut room = Vec::new();
    room.try_reserve_exact(page.len()).ok()?;
    room.resize(page.len() - 1, 0);
    let len = compress::pack(page, &mut room)?;
    copy(&room[..len])
}

impl Swap {
    fn write_to_disk(&mut self, slot: usize, page: &Page) -> Option<Slot> {
        if self.disk.is_none() {
            self.disk = Disk::find();
            if let Some(disk) = self.disk {
                log!("[swap] disk spill tier on {} at lba {}", disk.disk.name(), disk.start);
            }
        }
        self.disk?.write(slot, page)?;
        Some(Slot::OnDisk)
    }

    fn free_slot(&mut self) -> Option<usize> {
        let free = self.slots.iter().position(|slot| matches!(slot, Slot::Free));
        if free.is_none() && self.slots.len() < SLOTS {
            self.slots.try_reserve(1).ok()?;
            self.slots.push(Slot::Free);
            return Some(self.slots.len() - 1);
        }
        free
    }

    fn put(&mut self, page: &Page) -> Option<usize> {
        let slot = self.free_slot()?;
        self.slots[slot] =
            Slot::pack(page).or_else(|| self.write_to_disk(slot, page)).or_else(|| copy(page).map(Slot::Whole))?;
        self.pages_out += 1;
        Some(slot)
    }

    fn get(&mut self, slot: usize, page: &mut Page) -> Option<()> {
        let kept = self.slots.get(slot)?;
        if let Slot::OnDisk = kept {
            self.disk?.read(slot, page)?;
        } else {
            kept.unpack(page)?;
        }
        self.pages_in += 1;
        Some(())
    }

    fn duplicate(&mut self, slot: usize) -> Option<usize> {
        let copy = match self.slots.get(slot)? {
            Slot::Free => return None,
            Slot::Zero => Slot::Zero,
            Slot::Packed(bytes) => Slot::Packed(copy(bytes)?),
            Slot::Whole(bytes) => Slot::Whole(copy(bytes)?),
            Slot::OnDisk => {
                let mut page = copy(&[0; PAGE as usize])?;
                let page: &mut Page = page.as_mut_array()?;
                self.disk?.read(slot, page)?;
                return self.put(page);
            }
        };
        let new = self.free_slot()?;
        self.slots[new] = copy;
        Some(new)
    }

    fn print(&self, out: &mut impl Write) -> fmt::Result {
        let held = self.slots.iter().filter_map(|slot| match slot {
            Slot::Packed(bytes) | Slot::Whole(bytes) => Some(bytes.len()),
            _ => None,
        });
        let (count, bytes) = held.fold((0, 0), |(count, bytes), len| (count + 1, bytes + len));
        write!(out, "Backing:\tzram (compressed RAM)")?;
        if let Some(disk) = self.disk {
            write!(out, " + disk spill on {}", disk.disk.name())?;
        }
        writeln!(out, "\nSlots:\t{SLOTS}")?;
        writeln!(out, "Resident:\t{} pages", self.slots.iter().filter(|slot| !matches!(slot, Slot::Free)).count())?;
        writeln!(out, "PagesOut:\t{}\nPagesIn:\t{}\nRAM held:\t{bytes} bytes", self.pages_out, self.pages_in)?;
        let ratio = (count * PAGE as usize * 100).checked_div(bytes).unwrap_or(0);
        writeln!(out, "Ratio x100:\t{ratio}  (orig/held; higher = better, inf for all-zero)")
    }
}

/// The caller owns the frame, and nobody writes to it meanwhile.
pub fn put(frame: u64) -> Option<usize> {
    // SAFETY: the window maps every frame.
    let page = unsafe { &*window::<Page>(frame) };
    SWAP.lock().put(page)
}

/// Fills a frame that only the caller knows. The slot stays in use, so that nothing is lost if the page cannot be mapped.
pub fn read(slot: usize, frame: &Frame) -> Option<()> {
    // SAFETY: as above.
    let page = unsafe { &mut *window::<Page>(frame.address()) };
    SWAP.lock().get(slot, page)
}

pub fn duplicate(slot: usize) -> Option<usize> {
    SWAP.lock().duplicate(slot)
}

pub fn release(slot: usize) {
    let freed = SWAP.lock().slots.get_mut(slot).map(|slot| core::mem::replace(slot, Slot::Free));
    drop(freed);
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    SWAP.lock().print(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_come_back_as_they_went_out() {
        let mut noise = 1u32;
        let random: Page = core::array::from_fn(|_| {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (noise >> 24) as u8
        });
        let regular: Page = core::array::from_fn(|at| (at / 100) as u8);
        let empty = [0; PAGE as usize];
        assert!(Slot::pack(&random).is_none());
        let whole = Slot::Whole(copy(&random).expect("room"));
        for (page, slot) in [(empty, Slot::pack(&empty)), (regular, Slot::pack(&regular)), (random, Some(whole))] {
            let mut back = [1; PAGE as usize];
            slot.expect("a slot").unpack(&mut back).expect("the page");
            assert!(back == page);
        }
        assert_eq!(Slot::Free.unpack(&mut [0; PAGE as usize]), None);
    }

    #[test]
    fn a_copy_stays_when_the_first_page_goes() {
        let mut swap = Swap { slots: Vec::new(), disk: None, pages_out: 0, pages_in: 0 };
        for page in [[0; PAGE as usize], core::array::from_fn(|at| (at / 100) as u8)] {
            let first = swap.put(&page).expect("a slot");
            let second = swap.duplicate(first).expect("another slot");
            swap.slots[first] = Slot::Free;
            let mut back = [1; PAGE as usize];
            swap.get(second, &mut back).expect("the page");
            assert!(back == page && first != second);
        }
        assert_eq!(swap.duplicate(100), None);
    }
}
