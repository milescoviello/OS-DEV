use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::ffi::c_int;
use core::sync::atomic::{AtomicU64, Ordering::*};

use guests::paging::Tables;

use super::chips::Chips;
use super::seat::Seat;
use crate::cpu::{MOST_CPUS, time_stamp};
use crate::lock::{Lock, TaskGuard, TaskLock};
use crate::memory::frames::{self, Frame};
use crate::memory::tables::{self, ADDRESS, PRESENT, WRITABLE};
use crate::memory::{PAGE, flush, space};
use crate::processes::Process;
use crate::{log, timer, user};

const EXECUTABLE: u64 = 1 << 2;
const WRITTEN_BACK: u64 = 6 << 3;
const IGNORES_GUEST_TYPE: u64 = 1 << 6;
const IS_DIRTY: u64 = 1 << 9;
const END_OF_GUEST: u64 = 1 << 46;
pub const MOST_REGIONS: usize = 509;
const REASONS: usize = 64;
const PAGES_AT_ONCE: u64 = 16;
pub const IS_LOGGED: u32 = 1;
pub const IS_READ_ONLY: u32 = 2;

#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub number: u32,
    pub start: u64,
    pub len: u64,
    pub place: u64,
    pub flags: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    IsWrong,
    Overlaps,
    NoMemory,
}

pub enum Found {
    Memory,
    Device,
    Nothing,
}

struct Clock {
    value: u64,
    at: u64,
    offset: u64,
}

/// The hardware's tables hold a share of each frame, so a frame stays the guest's while the program changes its own
/// mappings.
pub struct Machine {
    owner: c_int,
    regions: TaskLock<Vec<Region>>,
    root: u64,
    changes: AtomicU64,
    seen: [AtomicU64; MOST_CPUS],
    clock: Lock<Clock>,
    cpus: AtomicU64,
    exits: [AtomicU64; REASONS],
    pub chips: Lock<Option<Chips>>,
    pub seats: Lock<Vec<(u32, Arc<Seat>)>>,
}

static MACHINES: Lock<Vec<Weak<Machine>>> = Lock::new(Vec::new());
/// A fork makes the program's pages copies for whoever writes next. If a guest got a page in the middle of that, its
/// writes and those of its program would go to different ones.
static MAPS: TaskLock<()> = TaskLock::new(());

pub fn stop_for_fork(process: Process) -> Option<TaskGuard<'static, ()>> {
    let own = |machine: &Arc<Machine>| machine.owner == process.id();
    if !MACHINES.lock().iter().filter_map(Weak::upgrade).any(|machine| own(&machine)) {
        return None;
    }
    let guard = MAPS.lock();
    let mut at = 0;
    loop {
        let machine = MACHINES.lock().get(at).map(Weak::upgrade);
        let Some(machine) = machine else { return Some(guard) };
        if let Some(machine) = machine.filter(own) {
            machine.unmap(0, END_OF_GUEST);
        }
        at += 1;
    }
}

impl Region {
    fn end(&self) -> u64 {
        self.start + self.len
    }

    fn is_right(&self) -> bool {
        (self.start | self.len | self.place).is_multiple_of(PAGE)
            && self.start.checked_add(self.len).is_some_and(|end| end <= END_OF_GUEST)
            && self.place.checked_add(self.len).is_some_and(|end| end <= 1 << 47)
            && self.flags & !(IS_LOGGED | IS_READ_ONLY) == 0
    }

    fn place_of(&self, address: u64) -> Option<u64> {
        (self.start..self.end()).contains(&address).then(|| self.place + (address - self.start))
    }
}

fn place_in(regions: &[Region], address: u64) -> Option<(u64, bool)> {
    regions.iter().find_map(|region| Some((region.place_of(address)?, region.flags & IS_READ_ONLY != 0)))
}

impl Machine {
    pub fn new(process: Process) -> Option<Arc<Self>> {
        let root = Frame::zeroed()?;
        let machine = Arc::new(Self {
            owner: process.id(),
            regions: TaskLock::new(Vec::new()),
            root: root.into_address(),
            changes: AtomicU64::new(1),
            seen: [const { AtomicU64::new(0) }; MOST_CPUS],
            clock: Lock::new(Clock { value: 0, at: 0, offset: 0 }),
            cpus: AtomicU64::new(0),
            exits: [const { AtomicU64::new(0) }; REASONS],
            chips: Lock::new(None),
            seats: Lock::new(Vec::new()),
        });
        let mut machines = MACHINES.lock();
        machines.retain(|machine| machine.strong_count() > 0);
        machines.try_reserve(1).ok()?;
        machines.push(Arc::downgrade(&machine));
        Some(machine)
    }

    pub fn belongs_to(&self, process: Process) -> bool {
        self.owner == process.id()
    }

    pub fn count_exit(&self, reason: u32) {
        self.exits[reason as usize % REASONS].fetch_add(1, Relaxed);
    }

    pub fn root(&self) -> u64 {
        self.root
    }

    pub fn has_cpus(&self) -> bool {
        self.cpus.load(Relaxed) != 0
    }

    pub fn take_number(&self, number: u32) -> bool {
        self.cpus.fetch_or(1 << number, Relaxed) & 1 << number == 0
    }

    pub fn give_number_back(&self, number: u32) {
        self.seats.lock().retain(|(other, _)| *other != number);
        self.cpus.fetch_and(!(1 << number), Relaxed);
    }

    pub fn add_seat(&self, number: u32, seat: Arc<Seat>) -> Option<()> {
        let mut seats = self.seats.lock();
        seats.try_reserve(1).ok()?;
        seats.push((number, seat));
        Some(())
    }

    pub fn is_outdated_on(&self, cpu: usize) -> bool {
        let changes = self.changes.load(Acquire);
        self.seen[cpu].swap(changes, Relaxed) != changes
    }

    fn place_of(&self, address: u64) -> Option<(u64, bool)> {
        place_in(&self.regions.lock(), address)
    }

    pub fn read(&self, address: u64, out: &mut [u8]) -> bool {
        self.place_of(address).is_some_and(|(place, _)| user::read(place, out))
    }

    pub fn write(&self, address: u64, data: &[u8]) -> bool {
        self.place_of(address).is_some_and(|(place, is_read_only)| !is_read_only && user::write(place, data))
    }

    pub fn is_memory(&self, address: u64, is_write: bool) -> bool {
        self.place_of(address).is_some_and(|(_, is_read_only)| !is_write || !is_read_only)
    }

    pub fn bring_in(&self, address: u64, is_write: bool) -> Found {
        let regions = self.regions.lock();
        let Some((place, is_read_only)) = place_in(&regions, address) else { return Found::Device };
        if is_write && is_read_only {
            return Found::Device;
        }
        let maps = MAPS.lock();
        if !self.bring_in_page(&maps, address, place, is_read_only) {
            return Found::Nothing;
        }
        // An exit costs as much as clearing several pages, and guests use most of their memory in order.
        let end = (address & !(PAGE - 1)) + PAGES_AT_ONCE * PAGE;
        let more = ((address & !(PAGE - 1)) + PAGE..end).step_by(PAGE as usize);
        for address in more.take_while(|next| next % (PAGES_AT_ONCE * PAGE) != 0) {
            let next = place_in(&regions, address).filter(|(_, is_next_read_only)| *is_next_read_only == is_read_only);
            if !next.is_some_and(|(place, _)| self.bring_in_page(&maps, address, place, is_read_only)) {
                break;
            }
        }
        Found::Memory
    }

    fn bring_in_page(&self, _maps: &TaskGuard<()>, address: u64, place: u64, is_read_only: bool) -> bool {
        if tables::entry_in(self.root, address) & PRESENT != 0 {
            return true;
        }
        // Even a page that the guest only reads has to be the program's own by now, or its next write goes elsewhere.
        if !user::prepare_write(place, 1) && !(is_read_only && user::is_range_ready(place, 1)) {
            return false;
        }
        let frame = tables::translate(tables::root(), place).and_then(|frame| Frame::shared(frame & ADDRESS));
        let Some(frame) = frame else { return false };
        let rights = if is_read_only { EXECUTABLE } else { EXECUTABLE | WRITABLE };
        let flags = rights | WRITTEN_BACK | IGNORES_GUEST_TYPE;
        if tables::map(self.root, address & ADDRESS, frame.address(), flags).is_none() {
            return false;
        }
        frame.into_address();
        true
    }

    fn unmap(&self, start: u64, len: u64) {
        const AT_ONCE: usize = 128;
        let mut pages = tables::pages(self.root, start..start + len);
        loop {
            let mut frames = [0; AT_ONCE];
            let mut count = 0;
            for (_, entry) in pages.by_ref().take(AT_ONCE) {
                frames[count] = entry.swap(0, AcqRel) & ADDRESS;
                count += 1;
            }
            if count == 0 {
                return;
            }
            self.changes.fetch_add(1, AcqRel);
            // A guest that runs on another CPU leaves it for the interrupt, and forgets the pages before it goes on.
            if flush::others_forget() {
                frames[..count].iter().for_each(|&frame| frames::release(frame));
            }
        }
    }

    pub fn set_region(&self, region: Region) -> Result<(), Refused> {
        if !region.is_right() {
            return Err(Refused::IsWrong);
        }
        let mut regions = self.regions.lock();
        let before = regions.iter().position(|other| other.number == region.number);
        if region.len == 0 {
            let before = regions.swap_remove(before.ok_or(Refused::IsWrong)?);
            self.unmap(before.start, before.len);
            return Ok(());
        }
        let is_in_the_way =
            |other: &Region| other.number != region.number && region.start < other.end() && other.start < region.end();
        if regions.iter().any(is_in_the_way) {
            return Err(Refused::Overlaps);
        }
        let Some(at) = before else {
            if regions.len() == MOST_REGIONS || regions.try_reserve(1).is_err() {
                return Err(Refused::NoMemory);
            }
            regions.push(region);
            return Ok(());
        };
        let before = core::mem::replace(&mut regions[at], region);
        if (before.len, before.place) != (region.len, region.place) {
            regions[at] = before;
            return Err(Refused::IsWrong);
        }
        let is_only_logged = before.start == region.start && (before.flags ^ region.flags) & IS_READ_ONLY == 0;
        if !is_only_logged {
            self.unmap(before.start, before.len);
        }
        Ok(())
    }

    pub fn take_written(&self, number: u32, keeps_track: bool) -> Option<Vec<u64>> {
        let regions = self.regions.lock();
        let region = regions.iter().find(|region| region.number == number && region.flags & IS_LOGGED != 0)?;
        let mut written = Vec::new();
        let words = (region.len / PAGE).div_ceil(64) as usize;
        written.try_reserve_exact(words).ok()?;
        written.resize(words, 0);
        let mut has_any = false;
        for (address, entry) in tables::pages(self.root, region.start..region.end()) {
            if !keeps_track || entry.fetch_and(!IS_DIRTY, AcqRel) & IS_DIRTY != 0 {
                let page = (address - region.start) / PAGE;
                written[(page / 64) as usize] |= 1 << (page % 64);
                has_any = true;
            }
        }
        if has_any && keeps_track {
            self.changes.fetch_add(1, AcqRel);
            flush::others_forget();
        }
        Some(written)
    }

    /// Programs set the counters of all virtual CPUs one after the other to the same value and mean the same moment.
    pub fn offset_for_counter(&self, value: u64) -> u64 {
        let now = time_stamp();
        let second = 1000 * timer::cycles_per_ms();
        let mut clock = self.clock.lock();
        let expected = clock.value.wrapping_add(now.wrapping_sub(clock.at));
        if clock.at == 0 || value.abs_diff(expected) > second {
            *clock = Clock { value, at: now, offset: value.wrapping_sub(now) };
        }
        clock.offset
    }
}

impl Machine {
    fn report_exits(&self) {
        const SHOWN: usize = 6;
        let mut counts: [(u64, usize); REASONS] =
            core::array::from_fn(|reason| (self.exits[reason].load(Relaxed), reason));
        counts.sort_unstable_by(|a, b| b.cmp(a));
        let all: u64 = counts.iter().map(|(count, _)| count).sum();
        if all > 0 {
            log!("[guests] a machine left its CPUs {all} times. Counts with reasons: {:?}", &counts[..SHOWN]);
        }
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.report_exits();
        space::destroy(self.root);
    }
}

pub struct GuestTables<'a>(pub &'a Machine);

impl Tables for GuestTables<'_> {
    fn entry(&mut self, place: u64, bytes: usize) -> Option<u64> {
        let mut entry = [0; 8];
        self.0.read(place, &mut entry[..bytes]).then_some(u64::from_le_bytes(entry))
    }

    fn set_entry(&mut self, place: u64, bytes: usize, value: u64) -> Option<()> {
        self.0.write(place, &value.to_le_bytes()[..bytes]).then_some(())
    }
}
