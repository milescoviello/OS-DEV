use core::sync::atomic::{Ordering::*, fence};

use crate::memory::PAGE;
use crate::shared::Buffer;

const ENTRY: usize = 16;
pub const ENTRIES: usize = PAGE as usize / ENTRY;
const CYCLE: u32 = 1 << 0;
const NEXT_CYCLE: u32 = 1 << 1;
const SUCCESS: u32 = 1;
const CAME_SHORT: u32 = 13;

#[derive(Clone, Copy)]
pub enum Kind {
    Data = 1,
    Setup = 2,
    ControlData = 3,
    ControlEnd = 4,
    Link = 6,
    EnableSlot = 9,
    DisableSlot = 10,
    SetAddress = 11,
    ConfigureEndpoints = 12,
    ChangeContext = 13,
    ResetEndpoint = 14,
    StopEndpoint = 15,
    SetDequeue = 16,
    Nothing = 23,
}

/// The controller owns an entry when its cycle bit is the one of this turn, which changes each time round.
pub struct Ring {
    entries: Buffer,
    next: usize,
    cycle: bool,
}

pub struct Event {
    pub kind: u32,
    pub address: u64,
    pub code: u32,
    pub rest: u32,
    pub slot: u8,
    pub context: usize,
}

impl Event {
    pub const fn is_success(&self) -> bool {
        self.code == SUCCESS
    }

    pub fn missing(&self) -> Option<usize> {
        [SUCCESS, CAME_SHORT].contains(&self.code).then_some(self.rest as usize)
    }
}

impl Ring {
    pub fn new() -> Option<Self> {
        Some(Self { entries: Buffer::new(PAGE as usize)?, next: 0, cycle: true })
    }

    pub fn empty(&mut self) {
        self.entries.copy_from(0, &[0; PAGE as usize]);
        (self.next, self.cycle) = (0, true);
    }

    pub fn first(&self) -> u64 {
        self.entries.address()
    }

    pub fn address(&self) -> u64 {
        self.first() + (self.next * ENTRY) as u64
    }

    pub fn start(&self) -> u64 {
        self.address() | u64::from(self.cycle)
    }

    pub fn index(&self, address: u64) -> Option<usize> {
        let index = usize::try_from(address.checked_sub(self.first())?).ok()? / ENTRY;
        (index < ENTRIES).then_some(index)
    }

    pub const fn next_index(&self) -> usize {
        self.next
    }

    fn write(&self, index: usize, value: u64, status: u32, control: u32) {
        let at = index * ENTRY;
        self.entries.write(at, value as u32);
        self.entries.write(at + 4, (value >> 32) as u32);
        self.entries.write(at + 8, status);
        fence(Release);
        self.entries.write(at + 12, control | if self.cycle { CYCLE } else { 0 });
    }

    pub fn put(&mut self, kind: Kind, value: u64, status: u32, control: u32) -> u64 {
        let address = self.address();
        self.write(self.next, value, status, (kind as u32) << 10 | control);
        self.next += 1;
        if self.next == ENTRIES - 1 {
            self.write(self.next, self.first(), 0, (Kind::Link as u32) << 10 | NEXT_CYCLE);
            self.next = 0;
            self.cycle = !self.cycle;
        }
        address
    }

    pub fn take_event(&mut self) -> Option<Event> {
        let at = self.next * ENTRY;
        let control: u32 = self.entries.read(at + 12);
        if (control & CYCLE != 0) != self.cycle {
            return None;
        }
        fence(Acquire);
        let (low, high, status): (u32, u32, u32) =
            (self.entries.read(at), self.entries.read(at + 4), self.entries.read(at + 8));
        self.next = (self.next + 1) % ENTRIES;
        self.cycle ^= self.next == 0;
        Some(Event {
            kind: control >> 10 & 0x3F,
            address: u64::from(high) << 32 | u64::from(low),
            code: status >> 24,
            rest: status & 0xFF_FFFF,
            slot: (control >> 24) as u8,
            context: (control >> 16 & 0x1F) as usize,
        })
    }
}
