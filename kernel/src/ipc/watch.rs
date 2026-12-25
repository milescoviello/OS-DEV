use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::ffi::c_int;

use super::Name;
use crate::lock::Lock;

const INSTANCES: usize = 8;
const WATCHES: usize = 8;
const EVENTS: usize = 31;
const NAME_SIZE: usize = 32;

const MODIFIED: u32 = 0x002;
const MOVED_HERE: u32 = 0x080;
const CREATED: u32 = 0x100;
const DELETED: u32 = 0x200;

#[derive(Clone, Copy)]
struct Event {
    watch: c_int,
    mask: u32,
    name: [u8; NAME_SIZE],
}

impl Event {
    const SIZE: usize = 4 * size_of::<u32>() + NAME_SIZE;

    fn write_to(self, out: &mut [u8; Self::SIZE]) {
        const COOKIE: u32 = 0;
        let (numbers, name) = out.split_at_mut(Self::SIZE - NAME_SIZE);
        let fields = [self.watch.cast_unsigned(), self.mask, COOKIE, NAME_SIZE as u32];
        for (place, field) in numbers.as_chunks_mut().0.iter_mut().zip(fields) {
            *place = field.to_ne_bytes();
        }
        name.copy_from_slice(&self.name);
    }
}

struct Watch {
    id: c_int,
    path: Name<63>,
    mask: u32,
}

struct Instance {
    next_id: c_int,
    watches: Vec<Watch>,
    events: VecDeque<Event>,
}

static ALL: Lock<[Option<Instance>; INSTANCES]> = Lock::new([const { None }; INSTANCES]);

pub fn new() -> Option<usize> {
    let mut all = ALL.lock();
    let slot = all.iter().position(Option::is_none)?;
    all[slot] = Some(Instance { next_id: 1, watches: Vec::new(), events: VecDeque::new() });
    Some(slot)
}

fn with<T>(index: usize, work: impl FnOnce(&mut Instance) -> T) -> Option<T> {
    ALL.lock().get_mut(index)?.as_mut().map(work)
}

pub fn end(index: usize) {
    if let Some(slot) = ALL.lock().get_mut(index) {
        *slot = None;
    }
}

pub fn add(index: usize, path: &[u8], mask: u32) -> Option<c_int> {
    with(index, |instance| instance.add(path, mask))?
}

pub fn remove(index: usize, id: c_int) -> Option<()> {
    with(index, |instance| {
        let place = instance.watches.iter().position(|watch| watch.id == id)?;
        instance.watches.remove(place);
        Some(())
    })?
}

pub fn unread(index: usize) -> Option<usize> {
    with(index, |instance| instance.events.len() * Event::SIZE)
}

pub fn read(index: usize, out: &mut [u8]) -> Option<usize> {
    with(index, |instance| {
        let count = instance.events.len().min(out.len() / Event::SIZE);
        for (place, event) in out.as_chunks_mut().0.iter_mut().zip(instance.events.drain(..count)) {
            event.write_to(place);
        }
        count * Event::SIZE
    })
}

impl Instance {
    fn add(&mut self, path: &[u8], mask: u32) -> Option<c_int> {
        if self.watches.len() == WATCHES || self.watches.try_reserve(1).is_err() {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        let path = Name::cut(path).unwrap_or(Name::EMPTY);
        self.watches.push(Watch { id, path, mask: if mask == 0 { u32::MAX } else { mask } });
        Some(id)
    }

    /// Events that do not fit are dropped, so a program that never reads cannot fill the kernel's memory.
    fn note(&mut self, mask: u32, path: &[u8]) {
        let file = path.rsplit(|&byte| byte == b'/').next().unwrap_or_default();
        let mut name = [0; NAME_SIZE];
        let len = file.len().min(NAME_SIZE - 1);
        name[..len].copy_from_slice(&file[..len]);
        for watch in self.watches.iter().filter(|watch| watch.mask & mask != 0 && watch.is_part_of(path)) {
            if self.events.len() < EVENTS && self.events.try_reserve(1).is_ok() {
                self.events.push_back(Event { watch: watch.id, mask, name });
            }
        }
    }
}

impl Watch {
    fn is_part_of(&self, path: &[u8]) -> bool {
        let wanted = self.path.as_bytes();
        wanted.is_empty() || path.windows(wanted.len()).any(|part| part == wanted)
    }
}

pub fn note(operation: u8, path: &[u8]) {
    let mask = match operation {
        b'd' => DELETED,
        b'm' | b'l' => CREATED,
        b'r' => MOVED_HERE,
        _ => MODIFIED,
    };
    ALL.lock().iter_mut().flatten().for_each(|instance| instance.note(mask, path));
}
