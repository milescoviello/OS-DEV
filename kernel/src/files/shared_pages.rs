use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::ops::Range;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};

use super::open_path::{OpenPath, lasting};
use super::{Path, Result};
use crate::lock::{Lock, TaskLock};
use crate::memory::frames::{self, Frame};
use crate::memory::{PAGE, window};

const IN_GROUP: usize = 512;
const MOST_KEPT: usize = 1024;

pub struct SharedPages {
    /// Held from a change on the disk to the same change in the pages, or a page could be read in between and stay old.
    changing: TaskLock<()>,
    groups: Lock<Vec<Vec<u64>>>,
    can_be_newer_than_disk: AtomicBool,
    programs: AtomicUsize,
    size_of_file: AtomicU64,
}

/// The last user of an entry may not go while this is locked, so only the one that is looked for is touched.
static ALL: Lock<Vec<(Path, Weak<SharedPages>)>> = Lock::new(Vec::new());
/// The next start of a program needs its files again.
static KEPT: Lock<Vec<Arc<SharedPages>>> = Lock::new(Vec::new());
static COUNT: AtomicUsize = AtomicUsize::new(0);

/// Linux does not let anyone write to a program that runs.
pub struct Running(Arc<SharedPages>);

impl Running {
    pub fn new(pages: &Arc<SharedPages>) -> Self {
        pages.programs.fetch_add(1, Relaxed);
        Self(pages.clone())
    }
}

impl Clone for Running {
    fn clone(&self) -> Self {
        Self::new(&self.0)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.programs.fetch_sub(1, Relaxed);
    }
}

pub fn is_running(name: &[u8]) -> bool {
    find_by_name(name).is_some_and(|pages| pages.programs.load(Relaxed) > 0)
}

fn split(page: u64) -> Option<(usize, usize)> {
    let page = usize::try_from(page).ok()?;
    Some((page / IN_GROUP, page % IN_GROUP))
}

fn frame_in(groups: &[Vec<u64>], page: u64) -> Option<u64> {
    let (group, place) = split(page)?;
    groups.get(group)?.get(place).copied().filter(|&frame| frame != 0)
}

fn place_in(all: &[(Path, Weak<SharedPages>)], path: &[u8]) -> core::result::Result<usize, usize> {
    all.binary_search_by(|(own, _)| own.bytes().cmp(path))
}

fn find(path: &[u8]) -> Option<Arc<SharedPages>> {
    let all = ALL.lock();
    place_in(&all, path).ok().and_then(|place| all[place].1.upgrade())
}

fn find_by_name(name: &[u8]) -> Option<Arc<SharedPages>> {
    lasting(name).map_or_else(|| find(name), |path| find(path.bytes()))
}

fn keep(pages: &Arc<SharedPages>) {
    let oldest = {
        let mut kept = KEPT.lock();
        if let Some(place) = kept.iter().rposition(|own| Arc::ptr_eq(own, pages)) {
            return kept[place..].rotate_left(1);
        }
        let oldest = (kept.len() == MOST_KEPT).then(|| kept.remove(0));
        if kept.try_reserve(1).is_ok() {
            kept.push(pages.clone());
        }
        oldest
    };
    drop(oldest);
}

fn take_kept(is_wanted: impl Fn(&Arc<SharedPages>) -> bool) -> Option<Arc<SharedPages>> {
    let mut kept = KEPT.lock();
    let place = kept.iter().position(is_wanted)?;
    Some(kept.remove(place))
}

pub fn forget(path: &Path) {
    let Some(pages) = find(path.bytes()) else { return };
    drop(take_kept(|own| Arc::ptr_eq(own, &pages)));
}

pub fn make_room(is_enough: impl Fn() -> bool) {
    while !is_enough() {
        let Some(unused) = take_kept(|pages| Arc::strong_count(pages) == 1) else { return };
        drop(unused);
    }
}

pub fn make_room_regularly() {
    const SHARE_THAT_STAYS_FREE: u64 = 16;
    const LARGEST_SHARE: u64 = 4;
    let ram = frames::bytes_of_ram();
    make_room(|| bytes() <= ram / LARGEST_SHARE && frames::bytes_free() >= ram / SHARE_THAT_STAYS_FREE);
}

pub fn bytes() -> u64 {
    COUNT.load(Relaxed) as u64 * PAGE
}

#[derive(Debug, PartialEq, Eq)]
struct Piece {
    page: u64,
    start_in_page: usize,
    part: Range<usize>,
}

fn pieces(at: u64, len: usize) -> impl Iterator<Item = Piece> {
    let end = at.saturating_add(len as u64);
    (at / PAGE..end.div_ceil(PAGE)).map(move |page| {
        let (start, stop) = ((page * PAGE).max(at), ((page + 1) * PAGE).min(end));
        Piece { page, start_in_page: (start % PAGE) as usize, part: (start - at) as usize..(stop - at) as usize }
    })
}

fn frame_with(part: &[u8]) -> Option<Frame> {
    let frame = Frame::new()?;
    let to = window::<u8>(frame.address());
    // SAFETY: nobody else knows the frame yet, and it has room for a page.
    unsafe {
        to.copy_from_nonoverlapping(part.as_ptr(), part.len());
        to.add(part.len()).write_bytes(0, PAGE as usize - part.len());
    }
    Some(frame)
}

impl SharedPages {
    fn new() -> Self {
        Self {
            changing: TaskLock::new(()),
            groups: Lock::new(Vec::new()),
            can_be_newer_than_disk: AtomicBool::new(false),
            programs: AtomicUsize::new(0),
            size_of_file: AtomicU64::new(u64::MAX),
        }
    }

    fn find_or_add(path: &Path) -> Option<Arc<Self>> {
        if let Some(found) = find(path.bytes()) {
            return Some(found);
        }
        let new = Arc::new(Self::new());
        let mut all = ALL.lock();
        match place_in(&all, path.bytes()) {
            Ok(place) => {
                if let Some(found) = all[place].1.upgrade() {
                    return Some(found);
                }
                all[place].1 = Arc::downgrade(&new);
            }
            Err(place) => {
                all.try_reserve(1).ok()?;
                all.insert(place, (path.clone(), Arc::downgrade(&new)));
            }
        }
        drop(all);
        {
            let _turn = new.changing.lock();
            new.size_of_file.store(size_of(path.bytes()), Release);
        }
        Some(new)
    }

    pub fn to_write(path: &OpenPath) -> Option<Arc<Self>> {
        let pages = Self::to_read(path).or_else(|| Self::find_or_add(path))?;
        pages.can_be_newer_than_disk.store(true, Release);
        Some(pages)
    }

    /// Without an inode, a file with the same name can be another one a moment later.
    pub fn to_read(path: &OpenPath) -> Option<Arc<Self>> {
        let pages = path.has_inode().then(|| Self::find_or_add(path))??;
        keep(&pages);
        Some(pages)
    }

    pub fn size_of_file(&self) -> u64 {
        self.size_of_file.load(Acquire)
    }

    pub fn present(&self, page: u64) -> Option<Frame> {
        let groups = self.groups.lock();
        Frame::shared(frame_in(&groups, page)?)
    }

    fn has(&self, page: u64) -> bool {
        frame_in(&self.groups.lock(), page).is_some()
    }

    fn add(&self, page: u64, frame: Frame) -> Option<Frame> {
        let (group, place) = split(page)?;
        let mut groups = self.groups.lock();
        if groups.len() <= group {
            let more = group + 1 - groups.len();
            groups.try_reserve(more).ok()?;
            groups.resize_with(group + 1, Vec::new);
        }
        let group = &mut groups[group];
        if group.is_empty() {
            group.try_reserve_exact(IN_GROUP).ok()?;
            group.resize(IN_GROUP, 0);
        }
        if group[place] == 0 {
            group[place] = frame.into_address();
            COUNT.fetch_add(1, Relaxed);
        }
        Frame::shared(group[place])
    }

    pub fn page(&self, page: u64, read: impl FnOnce(&mut [u8]) -> Option<()>) -> Option<Frame> {
        if let Some(frame) = self.present(page) {
            return Some(frame);
        }
        let _turn = self.changing.lock();
        let frame = Frame::zeroed()?;
        // SAFETY: nobody else knows the frame yet, and it has room for a page.
        read(unsafe { core::slice::from_raw_parts_mut(window::<u8>(frame.address()), PAGE as usize) })?;
        self.add(page, frame)
    }

    pub fn bring_in(&self, pages: Range<u64>, read: impl FnOnce(u64, &mut [u8]) -> Option<usize>) -> Option<()> {
        let _turn = self.changing.lock();
        let is_missing = |page: &u64| !self.has(*page);
        let Some(first) = pages.clone().find(is_missing) else { return Some(()) };
        let last = pages.rev().find(is_missing)?;
        let len = ((last - first + 1) * PAGE) as usize;
        let mut data = Vec::new();
        data.try_reserve_exact(len).ok()?;
        data.resize(len, 0);
        let len = read(first * PAGE, &mut data)?;
        let read = (first..).zip(data[..len].chunks(PAGE as usize));
        for (page, part) in read.filter(|(page, _)| is_missing(page)) {
            self.add(page, frame_with(part)?)?;
        }
        Some(())
    }

    fn put(&self, at: u64, data: &[u8]) {
        for Piece { page, start_in_page, part } in pieces(at, data.len()) {
            let Some(frame) = self.present(page) else { continue };
            let data = &data[part];
            // SAFETY: the piece ends with its page. Programs that have the page see each byte before or after.
            unsafe {
                window::<u8>(frame.address()).add(start_in_page).copy_from_nonoverlapping(data.as_ptr(), data.len())
            };
        }
    }

    fn get(&self, at: u64, out: &mut [u8]) {
        for Piece { page, start_in_page, part } in pieces(at, out.len()) {
            let Some(frame) = self.present(page) else { continue };
            let out = &mut out[part];
            // SAFETY: as in `put`.
            unsafe {
                window::<u8>(frame.address()).add(start_in_page).copy_to_nonoverlapping(out.as_mut_ptr(), out.len())
            };
        }
    }

    fn clear(&self, range: Range<u64>) {
        const ZEROS: [u8; PAGE as usize] = [0; PAGE as usize];
        let end = range.end.min((self.groups.lock().len() * IN_GROUP) as u64 * PAGE);
        for Piece { page, start_in_page, part } in pieces(range.start, end.saturating_sub(range.start) as usize) {
            self.put(page * PAGE + start_in_page as u64, &ZEROS[..part.len()]);
        }
    }

    /// What a program wrote behind the end of the file does not become a part of it when the file grows.
    fn change_size(&self, before: u64, now: u64) {
        self.size_of_file.store(now, Release);
        if before != now {
            self.clear(before.min(now)..u64::MAX);
        }
    }
}

impl Drop for SharedPages {
    fn drop(&mut self) {
        ALL.lock().retain(|(_, pages)| pages.strong_count() > 0);
        let groups = core::mem::take(&mut *self.groups.lock());
        for &frame in groups.iter().flatten().filter(|&&frame| frame != 0) {
            frames::release(frame);
            COUNT.fetch_sub(1, Relaxed);
        }
    }
}

fn size_of(path: &[u8]) -> u64 {
    super::status(path, true).map_or(0, |(status, _)| status.size)
}

pub fn read_at(path: &[u8], at: u64, out: &mut [u8]) -> Result<usize> {
    let len = super::read_stored(path, at, out)?;
    if let Some(shared) = find(path).filter(|shared| shared.can_be_newer_than_disk.load(Acquire)) {
        shared.get(at, &mut out[..len]);
    }
    Ok(len)
}

fn change<T>(shared: Option<Arc<SharedPages>>, run: impl FnOnce(Option<&SharedPages>) -> Result<T>) -> Result<T> {
    let _turn = shared.as_ref().map(|shared| shared.changing.lock());
    run(shared.as_deref())
}

pub fn write_at(path: &[u8], at: u64, data: &[u8]) -> Result<usize> {
    change(find(path), |shared| {
        let before = shared.map(|_| size_of(path));
        let len = super::store_at(path, at, data)?;
        if let Some((shared, before)) = shared.zip(before) {
            shared.change_size(before, before.max(at + len as u64));
            shared.put(at, &data[..len]);
        }
        Ok(len)
    })
}

pub fn write(name: &[u8], data: &[u8]) -> Result<usize> {
    change(find_by_name(name), |shared| {
        let len = super::store(name, data)?;
        if let Some(shared) = shared {
            shared.size_of_file.store(data.len() as u64, Release);
            shared.clear(0..u64::MAX);
            shared.put(0, data);
        }
        Ok(len)
    })
}

pub fn resize(name: &[u8], size: u64) -> Result<()> {
    change(find_by_name(name), |shared| {
        let before = shared.map(|_| size_of(name));
        super::resize_stored(name, size)?;
        if let Some((shared, before)) = shared.zip(before) {
            shared.change_size(before, size);
        }
        Ok(())
    })
}

pub fn punch(name: &[u8], at: u64, len: u64) -> Result<i64> {
    change(find_by_name(name), |shared| {
        let count = super::punch_stored(name, at, len)?;
        if let Some(shared) = shared {
            shared.clear(at..at.saturating_add(len));
        }
        Ok(count)
    })
}

/// `data` can be one of the pages, which are not changed.
pub fn save_at(path: &[u8], at: u64, data: &[u8]) -> Result<usize> {
    change(find(path), |_| super::store_at(path, at, data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_split_at_the_ends_of_pages() {
        let split =
            |at, len| pieces(at, len).map(|piece| (piece.page, piece.start_in_page, piece.part)).collect::<Vec<_>>();
        assert_eq!(split(0, 0), []);
        assert_eq!(split(4096, 4096), [(1, 0, 0..4096)]);
        assert_eq!(split(4000, 5000), [(0, 4000, 0..96), (1, 0, 96..4192), (2, 0, 4192..5000)]);
        assert_eq!(split(5, 7), [(0, 5, 0..7)]);
    }
}
