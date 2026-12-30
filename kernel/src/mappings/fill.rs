use super::fault::{PAGES_AROUND, flags_of_shared_page};
use super::*;
use crate::files::{self, Path};
use crate::lock::with_interrupts;
use crate::memory::frames::Frame;
use crate::memory::{tables, window};
use crate::storage::mount::ext2 as volume;

const TRIES: usize = 3;

/// A file system can return less than it was asked for in the middle of a file.
fn read_part(path: &Path, offset: u64, out: &mut [u8]) -> files::Result<usize> {
    let mut len = 0;
    while len < out.len() {
        match files::read_at(path.bytes(), offset + len as u64, &mut out[len..]) {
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

/// The image of a program goes on behind its file with zeros. Of a file that a program mapped, there is nothing more.
pub fn is_behind_the_file(mapping: &Mapping, page: u64) -> bool {
    let Content::File { path, offset, filled: None, pages, .. } = &mapping.content else { return false };
    let status = || files::status(path.bytes(), true).map_or(u64::MAX, |(status, _)| status.size);
    offset + (page - mapping.start) >= pages.as_ref().map_or_else(status, |pages| pages.size_of_file())
}

fn filled_at(filled: Option<u64>, offset: u64, len: u64) -> u64 {
    filled.map_or(len, |filled| filled.saturating_sub(offset).min(len))
}

impl Space {
    /// The space was free while the file was read, so another thread can have changed the mapping or filled the page.
    fn put_page(
        &mut self,
        root: u64,
        page: u64,
        (before, path): (&Mapping, &Path),
        frame: Frame,
        flags: u64,
    ) -> Option<()> {
        let Some(mapping) = self.ranges.find(page) else { return Some(()) };
        let is_same = match (&mapping.content, &before.content) {
            (Content::File { path: now, offset, .. }, Content::File { offset: old, .. }) => {
                core::ptr::eq(&raw const ***now, path) && offset + (page - mapping.start) == old + (page - before.start)
            }
            _ => false,
        };
        if is_same && mapping.access == before.access && tables::entry_in(root, page) == 0 {
            tables::map(root, page, frame.address(), flags)?;
            frame.into_address();
        }
        Some(())
    }
}

pub fn block_around(mapping: &Mapping, page: u64) -> Option<Range<u64>> {
    let Content::File { offset, .. } = &mapping.content else { return None };
    let within = (offset + (page - mapping.start)) / PAGE % PAGES_AROUND;
    let start = page.saturating_sub(within * PAGE).max(mapping.start);
    Some(start..mapping.end.min(page + (PAGES_AROUND - within) * PAGE))
}

/// Behind the last byte from the file comes memory of the program's own, often in the same page.
pub fn is_all_from_file(mapping: &Mapping, at: u64) -> bool {
    matches!(mapping.content, Content::File { filled, .. } if filled.is_none_or(|filled| at + PAGE <= filled))
}

/// One command of a disk driver carries all pages around, and costs little more than a single page does.
pub fn is_known_now(mapping: &Mapping, page: u64) -> bool {
    let Content::File { path, offset, pages: Some(pages), .. } = &mapping.content else { return false };
    let Some(around) = block_around(mapping, page) else { return false };
    let number = |address: u64| (offset + (address - mapping.start)) / PAGE;
    let read = |offset, out: &mut [u8]| read_part(path, offset, out).ok();
    let is_read = with_interrupts(|| pages.bring_in(number(around.start)..number(around.end), read)).is_some();
    is_read && is_all_from_file(mapping, page - mapping.start) && pages.present(number(page)).is_some()
}

pub fn one_page(process: Process, mapping: &Mapping, page: u64) -> Option<()> {
    let Content::File { path, offset, filled, pages, .. } = &mapping.content else { return None };
    let at = page - mapping.start;
    if let Some(pages) = pages.as_ref().filter(|_| is_all_from_file(mapping, at)) {
        let read = |out: &mut [u8]| read_page(mapping, path, offset + at, out);
        let frame = with_interrupts(|| pages.page((offset + at) / PAGE, read))?;
        return space(process).put_page(root_of(process), page, (mapping, path), frame, flags_of_shared_page(mapping));
    }
    let frame = Frame::zeroed()?;
    let len = filled_at(*filled, at, PAGE) as usize;
    // SAFETY: nobody else knows the frame yet, and it has room for a page.
    let out = unsafe { core::slice::from_raw_parts_mut(window::<u8>(frame.address()), len) };
    with_interrupts(|| read_page(mapping, path, offset + at, out))?;
    space(process).put_page(root_of(process), page, (mapping, path), frame, page_flags(mapping.access))
}
