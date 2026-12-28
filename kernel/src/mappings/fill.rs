use alloc::vec::Vec;

use super::*;
use crate::files::{self, Path, shared_pages};
use crate::lock::with_interrupts;
use crate::memory::frames::Frame;
use crate::memory::{tables, window};
use crate::storage::mount::ext2 as volume;

const TRIES: usize = 3;

/// A file system can return less than it was asked for in the middle of a file.
fn read_part(path: &Path, offset: u64, out: &mut [u8]) -> files::Result<usize> {
    let mut len = 0;
    while len < out.len() {
        match shared_pages::read_at(path.bytes(), offset + len as u64, &mut out[len..]) {
            Ok(0) => break,
            Ok(more) => len += more,
            Err(error) if len == 0 => return Err(error),
            Err(_) => break,
        }
    }
    Ok(len)
}

/// A file that is deleted while a program has it mapped stays on a volume with inodes. On the others it is gone, and its
/// pages are zeros then. Code is never replaced by zeros, and neither is anything that the disk failed to deliver.
fn is_gone(path: &Path, errors_before: u64) -> bool {
    files::status(path.bytes(), true).is_err() && volume::errors() == errors_before
}

fn read_page(mapping: &Mapping, path: &Path, offset: u64, out: &mut [u8]) -> Option<()> {
    let errors = volume::errors();
    if (0..TRIES).any(|_| read_part(path, offset, out).is_ok()) {
        return Some(());
    }
    files::forget_cached(path.bytes());
    if read_part(path, offset, out).is_ok() {
        return Some(());
    }
    if !mapping.allows(EXECUTE) && is_gone(path, errors) {
        return Some(());
    }
    log!("[fault] a page of {:?} at {offset:#x} could not be read, so the program cannot go on", path.as_c());
    None
}

fn filled_at(filled: Option<u64>, offset: u64, len: u64) -> u64 {
    filled.map_or(len, |filled| filled.saturating_sub(offset).min(len))
}

impl Space {
    /// The space was free while the file was read, so another thread can have changed the mapping or filled the page.
    fn put_page(&mut self, root: u64, page: u64, source: (&Mapping, &Path), frame: Frame) -> Option<()> {
        let (before, path) = source;
        let Some(mapping) = self.ranges.find(page) else { return Some(()) };
        let is_same = match (&mapping.content, &before.content) {
            (Content::File { path: now, offset, .. }, Content::File { offset: old, .. }) => {
                core::ptr::eq(&raw const ***now, path) && offset + (page - mapping.start) == old + (page - before.start)
            }
            _ => false,
        };
        if is_same && tables::entry_in(root, page) == 0 {
            tables::map(root, page, frame.address(), page_flags(mapping.access))?;
            frame.into_address();
        }
        Some(())
    }
}

/// One command of a disk driver carries this much, and costs little more than a single page does.
fn block_around(mapping: &Mapping, page: u64) -> Option<(u64, u64)> {
    const PAGES: u64 = 16;
    let Content::File { offset, .. } = &mapping.content else { return None };
    let within = (offset + (page - mapping.start)) / PAGE % PAGES;
    let start = page.saturating_sub(within * PAGE).max(mapping.start);
    Some((start, mapping.end.min(page + (PAGES - within) * PAGE)))
}

fn read_block(process: Process, mapping: &Mapping, page: u64) -> Option<()> {
    let Content::File { path, offset, filled, .. } = &mapping.content else { return None };
    let (start, end) = block_around(mapping, page)?;
    let at = start - mapping.start;
    let len = filled_at(*filled, at, end - start) as usize;
    let mut data = Vec::new();
    data.try_reserve_exact(len).ok()?;
    data.resize(len, 0);
    let len = with_interrupts(|| read_part(path, offset + at, &mut data)).ok()?;
    for (page, part) in (start..).step_by(PAGE as usize).zip(data[..len].chunks(PAGE as usize)) {
        if tables::entry(page) != 0 {
            continue;
        }
        let frame = Frame::zeroed()?;
        // SAFETY: nobody else knows the frame yet, and it has room for a page.
        unsafe { window::<u8>(frame.address()).copy_from_nonoverlapping(part.as_ptr(), part.len()) };
        space(process).put_page(tables::root(), page, (mapping, path), frame)?;
    }
    (tables::entry(page) != 0).then_some(())
}

pub fn from_file(process: Process, mapping: &Mapping, page: u64) -> Option<()> {
    if !mapping.is_shared && read_block(process, mapping, page).is_some() {
        return Some(());
    }
    one_page(process, mapping, page)
}

pub fn one_page(process: Process, mapping: &Mapping, page: u64) -> Option<()> {
    let Content::File { path, offset, filled, shared } = &mapping.content else { return None };
    let at = page - mapping.start;
    if let Some(shared) = shared {
        let read = |out: &mut [u8]| read_page(mapping, path, offset + at, out);
        let frame = with_interrupts(|| shared.page((offset + at) / PAGE, read))?;
        return space(process).put_page(root_of(process), page, (mapping, path), frame);
    }
    let frame = Frame::zeroed()?;
    let len = filled_at(*filled, at, PAGE) as usize;
    // SAFETY: nobody else knows the frame yet, and it has room for a page.
    let out = unsafe { core::slice::from_raw_parts_mut(window::<u8>(frame.address()), len) };
    with_interrupts(|| read_page(mapping, path, offset + at, out))?;
    space(process).put_page(root_of(process), page, (mapping, path), frame)
}
