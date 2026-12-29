use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::*};

use super::*;
use crate::files::{self, Error, Path, shared_pages};
use crate::lock::with_interrupts;
use crate::memory::tables::{self, DIRTY, PRESENT};
use crate::memory::window;

const LARGEST_REWRITTEN: u64 = 16 << 20;
const AT_ONCE: usize = 64;

struct Changed<'a> {
    path: &'a Path,
    size: u64,
    whole: Option<Vec<u8>>,
}

fn read_whole(path: &Path, size: u64) -> Option<Vec<u8>> {
    let mut whole = Vec::new();
    whole.try_reserve_exact(size as usize).ok()?;
    whole.resize(size as usize, 0);
    let len = files::read_at(path.bytes(), 0, &mut whole).unwrap_or(0);
    whole[len..].fill(0);
    Some(whole)
}

impl Changed<'_> {
    fn write(&mut self, offset: u64, frame: u64) -> Option<()> {
        let len = self.size.checked_sub(offset)?.min(PAGE);
        // SAFETY: the page stays mapped while the space is locked, and programs change it only byte by byte.
        let data = unsafe { core::slice::from_raw_parts(window::<u8>(frame), len as usize) };
        if self.whole.is_none() {
            match shared_pages::save_at(self.path.bytes(), offset, data) {
                Err(Error::Unsupported) if self.size <= LARGEST_REWRITTEN => {
                    self.whole = Some(read_whole(self.path, self.size)?);
                }
                written => return written.ok().map(|_| ()),
            }
        }
        self.whole.as_mut()?[offset as usize..][..data.len()].copy_from_slice(data);
        Some(())
    }

    fn finish(self) -> Option<()> {
        let Some(whole) = self.whole else { return Some(()) };
        files::write(self.path.bytes(), &whole).ok().map(|_| ())
    }
}

/// No CPU uses the tables of a memory that is taken down.
pub struct Tables {
    root: u64,
    process: Option<Process>,
}

impl Tables {
    pub fn of(process: Process) -> Self {
        Self { root: root_of(process), process: Some(process) }
    }

    pub fn of_nobody(root: u64) -> Self {
        Self { root: root & ADDRESS, process: None }
    }

    fn others_forget(&self) {
        self.process.map(others_forget);
    }
}

type Page = (u64, &'static AtomicU64);

fn dirty_pages(root: u64, range: Range<u64>) -> impl Iterator<Item = Page> {
    tables::pages(root, range).filter(|(_, entry)| entry.load(Relaxed) & (PRESENT | DIRTY) == PRESENT | DIRTY)
}

/// A page is marked clean before it is written, so that a change during the write marks it again.
fn write_mapping(tables: &Tables, mapping: &Mapping, path: &Path, offset: u64, range: Range<u64>) -> Option<()> {
    let mut pages = dirty_pages(tables.root, range).peekable();
    pages.peek()?;
    let (status, _) = files::status(path.bytes(), true).ok()?;
    let mut file = Changed { path, size: status.size, whole: None };
    let mut is_complete = true;
    while pages.peek().is_some() {
        let mut batch = [(0, 0); AT_ONCE];
        let mut count = 0;
        for (place, (address, entry)) in batch.iter_mut().zip(&mut pages) {
            *place = (address, entry.fetch_and(!DIRTY, AcqRel) & ADDRESS);
            tables::forget(address);
            count += 1;
        }
        tables.others_forget();
        for (address, frame) in &batch[..count] {
            let at = offset + (address - mapping.start);
            is_complete &= at >= file.size || file.write(at, *frame).is_some();
        }
    }
    (file.finish().is_some() && is_complete).then_some(())
}

impl Space {
    pub fn write_back(&self, tables: &Tables, range: &Range<u64>) {
        for mapping in self.ranges.within(range).iter().filter(|mapping| mapping.is_shared) {
            let Content::File { path, offset, .. } = &mapping.content else { continue };
            let part = range.start.max(mapping.start)..range.end.min(mapping.end);
            let has_changes = dirty_pages(tables.root, part.clone()).next().is_some();
            let write = || write_mapping(tables, mapping, path, *offset, part);
            if has_changes && with_interrupts(write).is_none() {
                log!("[vmm] a mapping of {:?} could not be written back completely", path.as_c());
            }
        }
    }
}
