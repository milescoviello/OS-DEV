use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;
use core::ffi::c_int;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use super::Path;
use crate::linux_calls::paths::without_links;
use crate::lock::Lock;
use crate::task::Task;
use crate::wait::{Wait, Waiters};

const MOST_LISTS: usize = 1024;
const MOST_WATCHES: usize = 1 << 16;
const MOST_EVENTS: usize = 1 << 14;
const NO_WATCH: c_int = -1;

pub const READ: u32 = 0x1;
pub const WRITTEN: u32 = 0x2;
pub const FACTS_CHANGED: u32 = 0x4;
pub const CLOSED_AFTER_WRITING: u32 = 0x8;
pub const CLOSED: u32 = 0x10;
pub const OPENED: u32 = 0x20;
const MOVED_AWAY: u32 = 0x40;
const MOVED_HERE: u32 = 0x80;
pub const MADE: u32 = 0x100;
pub const REMOVED: u32 = 0x200;
const IS_GONE: u32 = 0x400;
const WAS_MOVED: u32 = 0x800;
const LOST_EVENTS: u32 = 0x4000;
const WATCH_ENDED: u32 = 0x8000;
pub const EVERYTHING: u32 = 0xFFF;
pub const ONLY_DIRECTORIES: u32 = 1 << 24;
pub const LINKS_THEMSELVES: u32 = 1 << 25;
pub const ONLY_NEW: u32 = 1 << 28;
pub const ADDS: u32 = 1 << 29;
pub const IS_DIRECTORY: u32 = 1 << 30;
const ONCE: u32 = 1 << 31;

const ONLY_FOR_ITS_DIRECTORY: u32 = MOVED_AWAY | MOVED_HERE | MADE | REMOVED;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    IsThere,
    NoRoom,
}

#[derive(PartialEq, Eq)]
struct Event {
    watch: c_int,
    mask: u32,
    cookie: u32,
    name: Vec<u8>,
}

struct Watch {
    id: c_int,
    mask: u32,
}

struct List {
    next_id: c_int,
    watches: BTreeMap<Vec<u8>, Watch>,
    events: VecDeque<Event>,
}

struct Lists {
    all: Vec<Option<List>>,
    readers: Waiters,
    next_cookie: u32,
}

static LISTS: Lock<Lists> = Lock::new(Lists { all: Vec::new(), readers: Waiters::new(), next_cookie: 1 });
/// Every read and write asks for this, so it must not take the lock.
static WANTED: AtomicU32 = AtomicU32::new(0);

fn copy(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(bytes.len()).ok()?;
    copy.extend_from_slice(bytes);
    Some(copy)
}

fn without_slash(path: &[u8]) -> &[u8] {
    path.strip_suffix(b"/").filter(|rest| !rest.is_empty()).unwrap_or(path)
}

impl Event {
    const NUMBERS: usize = 4 * size_of::<u32>();

    fn room_for_name(&self) -> usize {
        const STEP: usize = 16;
        if self.name.is_empty() { 0 } else { (self.name.len() + 1).next_multiple_of(STEP) }
    }

    fn size(&self) -> usize {
        Self::NUMBERS + self.room_for_name()
    }

    fn write_to(&self, out: &mut [u8]) {
        let numbers = [self.watch.cast_unsigned(), self.mask, self.cookie, self.room_for_name() as u32];
        for (place, number) in out.as_chunks_mut().0.iter_mut().zip(numbers) {
            *place = number.to_ne_bytes();
        }
        let name = &mut out[Self::NUMBERS..self.size()];
        name.fill(0);
        name[..self.name.len()].copy_from_slice(&self.name);
    }
}

impl List {
    fn add_event(&mut self, event: Event) {
        if self.events.back() == Some(&event) || self.events.try_reserve(2).is_err() {
            return;
        }
        if self.events.len() < MOST_EVENTS {
            self.events.push_back(event);
        } else if self.events.len() == MOST_EVENTS {
            self.events.push_back(Event { watch: NO_WATCH, mask: LOST_EVENTS, cookie: 0, name: Vec::new() });
        }
    }

    fn tell(&mut self, path: &[u8], mask: u32, cookie: u32, name: &[u8]) -> bool {
        let Some(watch) = self.watches.get(path).filter(|watch| watch.mask & mask & EVERYTHING != 0) else {
            return false;
        };
        let (id, is_over) = (watch.id, watch.mask & ONCE != 0);
        if let Some(name) = copy(name) {
            self.add_event(Event { watch: id, mask, cookie, name });
        }
        if is_over {
            self.end_watch(path);
        }
        true
    }

    fn end_watch(&mut self, path: &[u8]) {
        if let Some(watch) = self.watches.remove(path) {
            self.add_event(Event { watch: watch.id, mask: WATCH_ENDED, cookie: 0, name: Vec::new() });
        }
    }

    fn move_watches(&mut self, from: &[u8], to: &[u8]) {
        let rest = |path: &[u8]| {
            path.strip_prefix(from).filter(|rest| rest.is_empty() || rest.starts_with(b"/")).and_then(copy)
        };
        let moved: Vec<Vec<u8>> = self.watches.keys().filter_map(|path| rest(path)).collect();
        for rest in moved {
            if let Some(watch) = self.watches.remove(&[from, &rest].concat()) {
                self.watches.insert([to, &rest].concat(), watch);
            }
        }
    }
}

impl Lists {
    fn on(&mut self, index: usize) -> Option<&mut List> {
        self.all.get_mut(index)?.as_mut()
    }

    fn note_wanted(&self) {
        let masks = self.all.iter().flatten().flat_map(|list| list.watches.values()).map(|watch| watch.mask);
        WANTED.store(masks.fold(0, |all, mask| all | mask) & EVERYTHING, Relaxed);
    }

    fn tell(&mut self, mask: u32, cookie: u32, path: &[u8]) {
        let path = without_slash(path);
        let parts = path.iter().rposition(|&byte| byte == b'/').map(|end| (&path[..end.max(1)], &path[end + 1..]));
        let mut is_told = false;
        for list in self.all.iter_mut().flatten() {
            if let Some((directory, name)) = parts {
                is_told |= list.tell(directory, mask, cookie, name);
            }
            if mask & ONLY_FOR_ITS_DIRECTORY == 0 {
                is_told |= list.tell(path, mask, cookie, b"");
            }
        }
        if is_told {
            self.readers.wake();
        }
    }

    fn end_watches_of(&mut self, path: &[u8]) {
        for list in self.all.iter_mut().flatten() {
            list.tell(path, IS_GONE, 0, b"");
            list.end_watch(path);
        }
        self.readers.wake();
        self.note_wanted();
    }
}

pub fn new() -> Option<usize> {
    let mut lists = LISTS.lock();
    let list = Some(List { next_id: 1, watches: BTreeMap::new(), events: VecDeque::new() });
    if let Some(index) = lists.all.iter().position(Option::is_none) {
        lists.all[index] = list;
        return Some(index);
    }
    (lists.all.len() < MOST_LISTS && lists.all.try_reserve(1).is_ok()).then(|| lists.all.push(list))?;
    Some(lists.all.len() - 1)
}

pub fn end(index: usize) {
    let mut lists = LISTS.lock();
    if let Some(list) = lists.all.get_mut(index) {
        *list = None;
    }
    lists.note_wanted();
}

pub fn add(index: usize, path: &[u8], mask: u32) -> Option<Result<c_int, Refused>> {
    let mut lists = LISTS.lock();
    let list = lists.on(index)?;
    let path = without_slash(path);
    let kept = mask & (EVERYTHING | ONCE);
    let id = if let Some(watch) = list.watches.get_mut(path) {
        if mask & ONLY_NEW != 0 {
            return Some(Err(Refused::IsThere));
        }
        watch.mask = if mask & ADDS != 0 { watch.mask | kept } else { kept };
        watch.id
    } else {
        let Some(path) = copy(path).filter(|_| list.watches.len() < MOST_WATCHES) else {
            return Some(Err(Refused::NoRoom));
        };
        let id = list.next_id;
        list.next_id = id.wrapping_add(1).max(1);
        list.watches.insert(path, Watch { id, mask: kept });
        id
    };
    lists.note_wanted();
    Some(Ok(id))
}

pub fn remove(index: usize, id: c_int) -> Option<()> {
    let mut lists = LISTS.lock();
    let list = lists.on(index)?;
    let path = list.watches.iter().find(|(_, watch)| watch.id == id).and_then(|(path, _)| copy(path))?;
    list.end_watch(&path);
    lists.readers.wake();
    lists.note_wanted();
    Some(())
}

pub fn unread(index: usize) -> Option<usize> {
    LISTS.lock().on(index).map(|list| list.events.iter().map(Event::size).sum())
}

#[derive(Debug, PartialEq, Eq)]
pub enum Taken {
    Bytes(usize),
    Nothing,
    NoRoom,
}

pub fn read(index: usize, out: &mut [u8], wait: Wait) -> Option<Taken> {
    let mut lists = LISTS.lock();
    lists.readers.leave();
    if lists.on(index)?.events.is_empty() {
        lists.readers.join_if(wait);
        return Some(Taken::Nothing);
    }
    let list = lists.on(index)?;
    let mut done = 0;
    while let Some(event) = list.events.front().filter(|event| event.size() <= out.len() - done) {
        event.write_to(&mut out[done..]);
        done += event.size();
        list.events.pop_front();
    }
    Some(if done == 0 { Taken::NoRoom } else { Taken::Bytes(done) })
}

pub fn hear(joins: bool) {
    LISTS.lock().readers.hear(joins);
}

pub fn times_changed() -> u32 {
    LISTS.lock().readers.times_woken()
}

pub fn forget(task: *mut Task) {
    LISTS.lock().readers.forget(task);
}

pub fn is_wanted(mask: u32) -> bool {
    WANTED.load(Relaxed) & mask != 0
}

pub fn is_anything_wanted() -> bool {
    is_wanted(EVERYTHING)
}

/// Watches have the real path of what they are for, and a program can use a file through a link or a path with dots.
fn settled(path: &[u8]) -> Vec<u8> {
    let path = without_slash(path);
    let (parent, name) = match path.iter().rposition(|&byte| byte == b'/').map(|end| path.split_at(end)) {
        Some((parent, name)) if !matches!(name, b"/." | b"/..") => (parent, name),
        _ => (path, &b""[..]),
    };
    let real = Path::new(&[parent]).ok().and_then(|parent| without_links(parent).ok());
    let parent = real.as_ref().map_or(parent, |real| if real.bytes() == b"/" { b"" } else { real.bytes() });
    [parent, name].concat()
}

pub fn tell(mask: u32, path: &[u8]) {
    if is_wanted(mask) {
        let path = settled(path);
        LISTS.lock().tell(mask, 0, &path);
    }
}

/// The directory hears nothing of this.
pub fn tell_itself(mask: u32, path: &[u8]) {
    if is_wanted(mask) {
        let path = settled(path);
        let mut lists = LISTS.lock();
        for list in lists.all.iter_mut().flatten() {
            list.tell(&path, mask, 0, b"");
        }
        lists.readers.wake();
    }
}

pub fn tell_gone(path: &[u8]) {
    if is_anything_wanted() {
        let path = settled(path);
        LISTS.lock().end_watches_of(&path);
    }
}

pub fn tell_moved(from: &[u8], to: &[u8], flag: u32, has_replaced: bool) {
    if !is_anything_wanted() {
        return;
    }
    let (from, to) = (&settled(from)[..], &settled(to)[..]);
    let mut lists = LISTS.lock();
    let cookie = lists.next_cookie;
    lists.next_cookie = cookie.wrapping_add(1).max(1);
    lists.tell(MOVED_AWAY | flag, cookie, from);
    lists.tell(MOVED_HERE | flag, cookie, to);
    if has_replaced {
        lists.end_watches_of(to);
    }
    for list in lists.all.iter_mut().flatten() {
        list.move_watches(from, to);
        list.tell(to, WAS_MOVED, 0, b"");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_all(index: usize) -> Vec<(c_int, u32, u32, Vec<u8>)> {
        let mut out = [0; 4096];
        let Some(Taken::Bytes(len)) = read(index, &mut out, Wait::GiveUp) else { return Vec::new() };
        let (mut rest, mut all) = (&out[..len], Vec::new());
        while !rest.is_empty() {
            let word = |at: usize| u32::from_ne_bytes(*rest[at..].first_chunk().unwrap());
            let (event, after) = rest.split_at(16 + word(12) as usize);
            let name = event[16..].split(|&byte| byte == 0).next().unwrap_or_default().to_vec();
            all.push((word(0).cast_signed(), word(4), word(8), name));
            rest = after;
        }
        all
    }

    #[test]
    fn a_directory_hears_of_its_files_and_a_file_of_itself() {
        let _alone = crate::cpu::TEST_TURN.lock();
        let list = new().unwrap();
        let directory = add(list, b"/a/", EVERYTHING).unwrap().unwrap();
        let file = add(list, b"/a/b", WRITTEN).unwrap().unwrap();
        tell(MADE, b"/a/c");
        tell(WRITTEN, b"/a/b");
        tell(WRITTEN, b"/a/x/c");
        tell(WRITTEN, b"/ab");
        let events = read_all(list);
        assert_eq!(
            events,
            [(directory, MADE, 0, b"c".to_vec()), (directory, WRITTEN, 0, b"b".to_vec()), (file, WRITTEN, 0, vec![])]
        );
        end(list);
        assert!(!is_anything_wanted());
    }

    #[test]
    fn a_watch_goes_with_what_it_watches() {
        let _alone = crate::cpu::TEST_TURN.lock();
        let list = new().unwrap();
        let [from, to, inside] =
            [&b"/x"[..], b"/y", b"/x/old/deep"].map(|path| add(list, path, EVERYTHING).unwrap().unwrap());
        tell_moved(b"/x/old", b"/y/new", IS_DIRECTORY, false);
        tell(MADE, b"/y/new/deep/file");
        let events = read_all(list);
        let cookie = events[0].2;
        assert!(cookie != 0);
        let expected = [
            (from, MOVED_AWAY | IS_DIRECTORY, cookie, b"old".to_vec()),
            (to, MOVED_HERE | IS_DIRECTORY, cookie, b"new".to_vec()),
            (inside, MADE, 0, b"file".to_vec()),
        ];
        assert_eq!(events, expected);
        tell_gone(b"/y/new/deep");
        assert_eq!(read_all(list), [(inside, IS_GONE, 0, vec![]), (inside, WATCH_ENDED, 0, vec![])]);
        assert_eq!(remove(list, inside), None);
        end(list);
    }

    #[test]
    fn a_reader_that_is_too_slow_hears_that_it_missed_some() {
        let _alone = crate::cpu::TEST_TURN.lock();
        let list = new().unwrap();
        add(list, b"/d", MADE).unwrap().unwrap();
        (0..MOST_EVENTS + 9).for_each(|number| tell(MADE, format!("/d/{number}").as_bytes()));
        let last = core::iter::repeat_with(|| read_all(list)).take_while(|events| !events.is_empty()).last().unwrap();
        assert_eq!(last.last().unwrap(), &(NO_WATCH, LOST_EVENTS, 0, vec![]));
        assert_eq!(read(list, &mut [0; 8], Wait::GiveUp), Some(Taken::Nothing));
        tell(MADE, b"/d/a");
        assert_eq!(read(list, &mut [0; 8], Wait::GiveUp), Some(Taken::NoRoom));
        end(list);
    }
}
