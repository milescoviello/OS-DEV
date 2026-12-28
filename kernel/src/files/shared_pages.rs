use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::ops::Range;
use core::sync::atomic::{AtomicUsize, Ordering::*};

use super::open_path::{OpenPath, place_of};
use super::{Path, Result};
use crate::lock::{Lock, TaskLock};
use crate::memory::frames::{self, Frame};
use crate::memory::{PAGE, window};

const IN_GROUP: usize = 512;

pub struct SharedPages {
    /// Held from a change on the disk to the same change in the pages, or a page could be read in between and stay old.
    changing: TaskLock<()>,
    groups: Lock<Vec<Vec<u64>>>,
}

/// The last user of an entry may not go while this is locked, so only the one that is looked for is touched.
static ALL: Lock<Vec<(Path, Weak<SharedPages>)>> = Lock::new(Vec::new());
static COUNT: AtomicUsize = AtomicUsize::new(0);

fn split(page: u64) -> Option<(usize, usize)> {
    let page = usize::try_from(page).ok()?;
    Some((page / IN_GROUP, page % IN_GROUP))
}

fn find_in(all: &[(Path, Weak<SharedPages>)], path: &[u8]) -> Option<Arc<SharedPages>> {
    all.iter().find_map(|(own, pages)| if own.bytes() == path { pages.upgrade() } else { None })
}

fn find(path: &[u8]) -> Option<Arc<SharedPages>> {
    if COUNT.load(Acquire) == 0 {
        return None;
    }
    find_in(&ALL.lock(), path)
}

fn find_by_name(name: &[u8]) -> Option<Arc<SharedPages>> {
    if COUNT.load(Acquire) == 0 || place_of(name).is_none() {
        return find(name);
    }
    find(OpenPath::new(name)?.bytes())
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

impl SharedPages {
    pub fn of(path: &Path) -> Option<Arc<Self>> {
        let new = Arc::new(Self { changing: TaskLock::new(()), groups: Lock::new(Vec::new()) });
        let mut all = ALL.lock();
        let found = find_in(&all, path.bytes());
        if found.is_some() {
            return found;
        }
        all.try_reserve(1).ok()?;
        all.push((path.clone(), Arc::downgrade(&new)));
        COUNT.store(all.len(), Release);
        Some(new)
    }

    fn present(&self, page: u64) -> Option<Frame> {
        let (group, place) = split(page)?;
        let groups = self.groups.lock();
        Frame::shared(*groups.get(group)?.get(place).filter(|&&frame| frame != 0)?)
    }

    fn keep(&self, page: u64, frame: Frame) -> Option<Frame> {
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
        self.keep(page, frame)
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

    fn clear_from(&self, at: u64) {
        const ZEROS: [u8; PAGE as usize] = [0; PAGE as usize];
        let len = self.groups.lock().len() * IN_GROUP;
        for Piece { page, start_in_page, part } in pieces(at, (len as u64 * PAGE).saturating_sub(at) as usize) {
            self.put(page * PAGE + start_in_page as u64, &ZEROS[..part.len()]);
        }
    }

    /// What a program wrote behind the end of the file does not become a part of it when the file grows.
    fn change_size(&self, before: u64, now: u64) {
        if before != now {
            self.clear_from(before.min(now));
        }
    }
}

impl Drop for SharedPages {
    fn drop(&mut self) {
        let mut all = ALL.lock();
        all.retain(|(_, pages)| pages.strong_count() > 0);
        COUNT.store(all.len(), Release);
        drop(all);
        let groups = core::mem::take(&mut *self.groups.lock());
        groups.iter().flatten().filter(|&&frame| frame != 0).for_each(|&frame| frames::release(frame));
    }
}

fn size_of(path: &[u8]) -> u64 {
    super::status(path, true).map_or(0, |(status, _)| status.size)
}

pub fn read_at(path: &[u8], at: u64, out: &mut [u8]) -> Result<usize> {
    let len = super::read_at(path, at, out)?;
    if let Some(shared) = find(path) {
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
        let len = super::write_at(path, at, data)?;
        if let Some((shared, before)) = shared.zip(before) {
            shared.change_size(before, before.max(at + len as u64));
            shared.put(at, &data[..len]);
        }
        Ok(len)
    })
}

pub fn write(name: &[u8], data: &[u8]) -> Result<usize> {
    change(find_by_name(name), |shared| {
        let len = super::write(name, data)?;
        if let Some(shared) = shared {
            shared.clear_from(0);
            shared.put(0, data);
        }
        Ok(len)
    })
}

pub fn resize(name: &[u8], size: u64) -> Result<()> {
    change(find_by_name(name), |shared| {
        let before = shared.map(|_| size_of(name));
        super::resize(name, size)?;
        if let Some((shared, before)) = shared.zip(before) {
            shared.change_size(before, size);
        }
        Ok(())
    })
}

/// `data` can be one of the pages, which are not changed.
pub fn save_at(path: &[u8], at: u64, data: &[u8]) -> Result<usize> {
    change(find(path), |_| super::write_at(path, at, data))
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
