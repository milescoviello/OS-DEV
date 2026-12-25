use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};
use core::fmt::{self, Write};

use capi::export;

use super::{PAGE, window};
use crate::bindings::{blockdev_count, blockdev_get, blockdev_read, blockdev_write};
use crate::lock::Lock;
use crate::{compress, log};

const SLOTS: usize = 8192;
const SECTORS_PER_PAGE: u32 = (PAGE / 512) as u32;
const SECTORS: u64 = SLOTS as u64 * SECTORS_PER_PAGE as u64;
const ROOM_BEFORE: u64 = 4096;
const START_ON_UNSIZED_DISK: u64 = 200_000;
const BOOT_DISK: &CStr = c"ata0";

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
    index: c_int,
    start: u64,
}

impl Disk {
    /// The boot disk holds the user's files up to its end, so it is never used.
    fn find() -> Option<Self> {
        // SAFETY: the list of disks only grows, and its names are C strings.
        (0..unsafe { blockdev_count() }).find_map(|index| unsafe {
            let disk = blockdev_get(index).as_ref()?;
            let is_usable = !disk.name.is_null()
                && disk.write.is_some()
                && !CStr::from_ptr(disk.name).to_bytes().starts_with(BOOT_DISK.to_bytes())
                && (disk.sectors == 0 || disk.sectors >= SECTORS + ROOM_BEFORE);
            let start = if disk.sectors == 0 { START_ON_UNSIZED_DISK } else { disk.sectors.wrapping_sub(SECTORS) };
            is_usable.then_some(Self { index, start })
        })
    }

    fn sector(self, slot: usize) -> u64 {
        self.start + slot as u64 * u64::from(SECTORS_PER_PAGE)
    }

    fn read(self, slot: usize, page: &mut Page) -> Option<()> {
        let start = page.as_mut_ptr().cast();
        // SAFETY: the page has as many bytes as the sectors read.
        let result = unsafe { blockdev_read(self.index, self.sector(slot), SECTORS_PER_PAGE, start) };
        (result >= 0).then_some(())
    }

    fn write(self, slot: usize, page: &Page) -> Option<()> {
        // SAFETY: the page has as many bytes as the sectors written.
        let result = unsafe { blockdev_write(self.index, self.sector(slot), SECTORS_PER_PAGE, page.as_ptr().cast()) };
        (result == 0).then_some(())
    }

    fn name(self) -> &'static CStr {
        // SAFETY: as in `find`.
        unsafe { CStr::from_ptr((*blockdev_get(self.index)).name) }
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
                log!("[swap] disk spill tier on {} at lba {}", disk.name().to_bytes().escape_ascii(), disk.start);
            }
        }
        self.disk?.write(slot, page)?;
        Some(Slot::OnDisk)
    }

    fn put(&mut self, page: &Page) -> Option<usize> {
        let slot = match self.slots.iter().position(|slot| matches!(slot, Slot::Free)) {
            Some(slot) => slot,
            None if self.slots.len() < SLOTS => {
                self.slots.try_reserve(1).ok()?;
                self.slots.push(Slot::Free);
                self.slots.len() - 1
            }
            None => return None,
        };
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

    fn print(&self, out: &mut impl Write) -> fmt::Result {
        let held = self.slots.iter().filter_map(|slot| match slot {
            Slot::Packed(bytes) | Slot::Whole(bytes) => Some(bytes.len()),
            _ => None,
        });
        let (count, bytes) = held.fold((0, 0), |(count, bytes), len| (count + 1, bytes + len));
        write!(out, "Backing:\tzram (compressed RAM)")?;
        if let Some(disk) = self.disk {
            write!(out, " + disk spill on {}", disk.name().to_bytes().escape_ascii())?;
        }
        writeln!(out, "\nSlots:\t{SLOTS}")?;
        writeln!(out, "Resident:\t{} pages", self.slots.iter().filter(|slot| !matches!(slot, Slot::Free)).count())?;
        writeln!(out, "PagesOut:\t{}\nPagesIn:\t{}\nRAM held:\t{bytes} bytes", self.pages_out, self.pages_in)?;
        let ratio = (count * PAGE as usize * 100).checked_div(bytes).unwrap_or(0);
        writeln!(out, "Ratio x100:\t{ratio}  (orig/held; higher = better, inf for all-zero)")
    }
}

fn index(slot: c_int) -> Option<usize> {
    usize::try_from(slot).ok()
}

export! {
    fn swap_active() -> c_int { 1 }
    fn swap_out(frame: u64) -> c_int {
        // SAFETY: the caller owns the frame, which the window maps.
        let page = unsafe { &*window::<Page>(frame) };
        SWAP.lock().put(page).map_or(-1, |slot| slot as c_int)
    }
    fn swap_in(slot: c_int, frame: u64) -> c_int {
        // SAFETY: as above.
        let page = unsafe { &mut *window::<Page>(frame) };
        let is_read = index(slot).and_then(|slot| SWAP.lock().get(slot, page));
        if is_read.is_some() { 0 } else { -1 }
    }
    fn swap_release(slot: c_int) {
        if let Some(slot) = index(slot).and_then(|slot| SWAP.lock().slots.get_mut(slot).map(|slot| core::mem::replace(slot, Slot::Free))) {
            drop(slot);
        }
    }
}

export! {
    unsafe fn swap_format(out: *mut c_char, room: c_int) -> c_int {
        crate::text::print_to(out, room, |out| SWAP.lock().print(out))
    }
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
}
