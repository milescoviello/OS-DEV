use alloc::sync::Arc;
use core::ffi::c_int;

use super::*;
use crate::bindings::{drm_map_frame_ref, drm_map_size};
use crate::files::Path;
use crate::ipc::shared_memory;
use crate::memory::frames::Frame;
use crate::memory::tables;
use crate::memory_files::{File, Shared};

#[derive(Clone, Copy)]
pub enum At {
    Anywhere {
        align: u64,
    },
    IfFree(u64),
    /// What is there goes away.
    Exactly(u64),
}

pub const ANYWHERE: At = At::Anywhere { align: PAGE };

impl Space {
    pub fn may_grow(&self, process: Process, more: u64) -> bool {
        let limit = process.get(|program| program.rlim_as);
        limit == 0 || self.ranges.total().saturating_add(more) <= limit
    }

    fn choose(&self, len: u64, align: u64) -> Option<u64> {
        let find = |start| self.ranges.find_gap(start..AREA.end, len, align);
        find(self.first_choice).or_else(|| find(AREA.start))
    }

    /// `prepare` gets the finished mapping before it can be found by anyone else.
    pub fn map(
        &mut self,
        process: Process,
        at: At,
        len: u64,
        content: Content,
        prepare: impl FnOnce(&mut Mapping),
    ) -> Option<u64> {
        if !self.may_grow(process, len) {
            return None;
        }
        let start = match at {
            At::Anywhere { align } => self.choose(len, align)?,
            At::IfFree(start) | At::Exactly(start) => start,
        };
        let range = start..start.checked_add(len)?;
        if start % PAGE != 0 || range.start < AREA.start || range.end > AREA.end {
            return None;
        }
        if let At::Exactly(_) = at {
            self.unmap(process, &range).ok()?;
        }
        let mut mapping = Mapping::new(range, content, READ | WRITE);
        prepare(&mut mapping);
        self.ranges.insert(mapping).ok()?;
        Some(start)
    }

    /// Undone when a page cannot be mapped.
    fn map_frames(
        &mut self,
        process: Process,
        len: u64,
        is_shared: bool,
        mut frame_at: impl FnMut(u64, u64) -> Option<Frame>,
    ) -> Option<u64> {
        let start = self.map(process, ANYWHERE, len, Content::Zeros, |mapping| mapping.is_shared = is_shared)?;
        let flags = page_flags(READ | WRITE);
        let is_mapped = (0..len).step_by(PAGE as usize).try_for_each(|offset| {
            let frame = frame_at(start, offset)?;
            tables::map(root_of(process), start + offset, frame.address(), flags)?;
            frame.into_address();
            Some(())
        });
        if is_mapped.is_none() {
            let _ = self.unmap(process, &(start..start + len));
        }
        is_mapped.map(|()| start)
    }
}

pub fn map_zeros(process: Process, at: At, len: u64) -> Option<u64> {
    let len = whole_pages(len)?;
    let at = match at {
        At::Anywhere { .. } if len >= HUGE_PAGE => At::Anywhere { align: HUGE_PAGE },
        at => at,
    };
    let mut space = space(process);
    let locks = space.locks_new;
    space.map(process, at, len, Content::Zeros, |mapping| mapping.is_locked = locks)
}

pub fn map_huge_zeros(process: Process, len: u64) -> Option<u64> {
    let len = len.checked_next_multiple_of(HUGE_PAGE).filter(|&len| len > 0)?;
    space(process).map(process, At::Anywhere { align: HUGE_PAGE }, len, Content::HugeZeros, |_| {})
}

pub fn map_file(process: Process, at: At, path: &[u8], len: u64, offset: u64, is_shared: bool) -> Option<u64> {
    let len = whole_pages(len).filter(|_| offset.is_multiple_of(PAGE))?;
    let path = Arc::new(Path::new(&[path]).ok()?);
    let content = Content::File { path, offset, filled: None };
    space(process).map(process, at, len, content, |mapping| mapping.is_shared = is_shared)
}

/// The file gets its memory now, so that a program with a mapping never faults for want of it.
pub fn map_memory_file(
    process: Process,
    file: File,
    len: u64,
    offset: u64,
    access: u8,
    is_shared: bool,
) -> Option<u64> {
    let len = whole_pages(len).filter(|_| offset.is_multiple_of(PAGE))?;
    file.reserve(offset.checked_add(len)?)?;
    let content = Content::MemoryFile { file: Shared::new(file), offset };
    space(process).map(process, ANYWHERE, len, content, |mapping| {
        (mapping.access, mapping.is_shared) = (access | READ, is_shared);
    })
}

pub fn map_graphics(process: Process, node: c_int, len: u64, offset: u64) -> Option<u64> {
    // SAFETY: only reads the size of what the node has there.
    let size = unsafe { drm_map_size(node, offset) };
    let len = whole_pages(len)?.min(size);
    let frame_at = |_, at: u64| {
        // SAFETY: the page is inside the object, and the frame comes with a reference for this mapping.
        let frame = unsafe { drm_map_frame_ref(node, offset, at / PAGE) };
        (frame != 0).then(|| Frame::from_address(frame))
    };
    space(process).map_frames(process, len, true, frame_at)
}

/// The same pages twice, one behind the other, so that a program can write over the end of its ring.
pub fn map_ring(process: Process, len: u64) -> Option<u64> {
    let len = whole_pages(len)?;
    space(process).map_frames(process, len.checked_mul(2)?, true, |start, offset| match offset.checked_sub(len) {
        None => Frame::zeroed(),
        Some(offset) => Frame::shared(tables::translate(root_of(process), start + offset)?),
    })
}

pub fn map_named(process: Process, name: &[u8], size: u64) -> Option<u64> {
    let frames = shared_memory::open(name, size)?;
    let len = frames.len() as u64 * PAGE;
    let mut frames = frames.into_iter();
    space(process).map_frames(process, len, true, |_, _| frames.next())
}
