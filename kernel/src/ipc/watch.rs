use alloc::collections::VecDeque;
use core::ffi::{c_char, c_int, c_long, c_ulong, c_void};

use alloc::vec::Vec;
use capi::export;

use super::{Name, bytes};
use crate::lock::Lock;

const INSTANCES: usize = 8;
const WATCHES: usize = 8;
const EVENTS: usize = 31;
const NAME_SIZE: usize = 32;

const MODIFIED: u32 = 0x002;
const MOVED_HERE: u32 = 0x080;
const CREATED: u32 = 0x100;
const DELETED: u32 = 0x200;

#[repr(C)]
#[derive(Clone, Copy)]
struct Event {
    watch: c_int,
    mask: u32,
    cookie: u32,
    name_size: u32,
    name: [u8; NAME_SIZE],
}

struct Watch {
    id: c_int,
    path: Name<63>,
    mask: u32,
}

struct Instance {
    owners: u32,
    next_id: c_int,
    watches: Vec<Watch>,
    events: VecDeque<Event>,
}

static ALL: Lock<[Option<Instance>; INSTANCES]> = Lock::new([const { None }; INSTANCES]);

fn new() -> Option<usize> {
    let mut all = ALL.lock();
    let slot = all.iter().position(Option::is_none)?;
    all[slot] = Some(Instance { owners: 1, next_id: 1, watches: Vec::new(), events: VecDeque::new() });
    Some(slot)
}

fn with<T>(index: c_int, work: impl FnOnce(&mut Option<Instance>) -> Option<T>) -> Option<T> {
    work(ALL.lock().get_mut(usize::try_from(index).ok()?)?)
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
                self.events.push_back(Event { watch: watch.id, mask, cookie: 0, name_size: NAME_SIZE as u32, name });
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

fn feed(operation: u8, path: &[u8]) {
    let mask = match operation {
        b'd' => DELETED,
        b'm' | b'l' => CREATED,
        b'r' => MOVED_HERE,
        _ => MODIFIED,
    };
    ALL.lock().iter_mut().flatten().for_each(|instance| instance.note(mask, path));
}

export! {
    fn inotify_new() -> c_int { new().map_or(-1, |index| index as c_int) }
    fn inotify_rm(index: c_int, id: c_int) -> c_int {
        let is_removed = with(index, |slot| {
            let watches = &mut slot.as_mut()?.watches;
            watches.remove(watches.iter().position(|watch| watch.id == id)?);
            Some(())
        });
        if is_removed.is_some() { 0 } else { -1 }
    }
    fn inotify_ref(index: c_int) {
        with(index, |slot| {
            slot.as_mut()?.owners += 1;
            Some(())
        });
    }
    fn inotify_free(index: c_int) {
        with(index, |slot| {
            let instance = slot.as_mut()?;
            instance.owners -= 1;
            if instance.owners == 0 {
                *slot = None;
            }
            Some(())
        });
    }
    fn inotify_ready(index: c_int) -> c_int {
        with(index, |slot| Some(!slot.as_ref()?.events.is_empty())).unwrap_or(false).into()
    }
    fn inotify_nread(index: c_int) -> c_long {
        with(index, |slot| Some((slot.as_ref()?.events.len() * size_of::<Event>()) as c_long)).unwrap_or(-1)
    }
}

export! {
    unsafe fn inotify_add(index: c_int, path: *const c_char, mask: u32) -> c_int {
        if path.is_null() {
            return -1;
        }
        with(index, |slot| slot.as_mut()?.add(bytes(path), mask)).unwrap_or(-1)
    }
    unsafe fn inotify_read(index: c_int, out: *mut c_void, room: c_ulong) -> c_long {
        let most = room as usize / size_of::<Event>();
        let count = with(index, |slot| {
            let events = &mut slot.as_mut()?.events;
            let count = events.len().min(most);
            for (at, event) in events.drain(..count).enumerate() {
                out.cast::<Event>().add(at).write_unaligned(event);
            }
            Some(count)
        });
        count.map_or(-1, |count| (count * size_of::<Event>()) as c_long)
    }
    unsafe fn inotify_feed(operation: c_char, path: *const c_char) {
        if !path.is_null() {
            feed(operation.cast_unsigned(), bytes(path));
        }
    }
}
