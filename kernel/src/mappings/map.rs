use crate::files::{open_path::OpenPath, shared_pages::SharedPages};
use alloc::sync::Arc;

use super::layout::Layout;
use super::unmap::drop_pages;
use super::*;
use crate::descriptors::pcm::Device;
use crate::guests;
use crate::ipc::shared_memory;
use crate::memory::frames::Frame;
use crate::memory::tables;
use crate::memory_files::{File, Shared};
use crate::render_node::Node;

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
        self.ranges.total().saturating_add(more) <= limits::get(process, Limit::Memory)
    }

    fn choose(&self, layout: &Layout, len: u64, align: u64) -> Option<u64> {
        let find = |area| self.ranges.find_gap(area, len, align);
        let area = &layout.area;
        find(self.first_choice..area.end).or_else(|| find(area.clone())).or_else(|| find(layout.more_area.clone()))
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
        let layout = Layout::of(process);
        let start = match at {
            At::Anywhere { align } => self.choose(layout, len, align)?,
            At::IfFree(start) | At::Exactly(start) => start,
        };
        let range = start..start.checked_add(len)?;
        if start % PAGE != 0 || !layout.allows(&range) {
            return None;
        }
        if let At::Exactly(_) = at {
            self.unmap(process, &range).ok()?;
            if range.end <= AREA.start {
                drop_pages(process, range.clone());
            }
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
        at: At,
        len: u64,
        access: u8,
        mut frame_at: impl FnMut(u64, u64) -> Option<Frame>,
    ) -> Option<u64> {
        let start = self.map(process, at, len, Content::Zeros, |mapping| {
            (mapping.access, mapping.is_shared) = (access, true);
        })?;
        let flags = page_flags(access);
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

pub fn map_zeros(process: Process, at: At, len: u64, is_shared: bool, is_stack: bool) -> Option<u64> {
    let len = whole_pages(len)?;
    let at = match at {
        At::Anywhere { .. } if len >= HUGE_PAGE && !is_stack => At::Anywhere { align: HUGE_PAGE },
        at => at,
    };
    let mut space = space(process);
    let locks = space.locks_new;
    space.map(process, at, len, Content::Zeros, |mapping| {
        (mapping.is_locked, mapping.is_shared, mapping.has_only_small_pages) = (locks, is_shared, is_stack);
    })
}

pub fn map_huge_zeros(process: Process, len: u64) -> Option<u64> {
    let len = len.checked_next_multiple_of(HUGE_PAGE).filter(|&len| len > 0)?;
    space(process).map(process, At::Anywhere { align: HUGE_PAGE }, len, Content::HugeZeros, |_| {})
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sharing {
    Private,
    ToRead,
    ToWrite,
}

impl Sharing {
    fn apply(self, mapping: &mut Mapping) {
        (mapping.is_shared, mapping.may_be_written) = (self != Self::Private, self != Self::ToRead);
        if self == Self::ToRead {
            mapping.access &= !WRITE;
        }
    }
}

pub fn map_file(process: Process, at: At, path: Arc<OpenPath>, len: u64, offset: u64, sharing: Sharing) -> Option<u64> {
    let len = whole_pages(len).filter(|_| offset.is_multiple_of(PAGE))?;
    let is_shared = sharing != Sharing::Private;
    let pages = if is_shared { Some(SharedPages::to_write(&path)?) } else { SharedPages::to_read(&path) };
    let content = Content::File { path, offset, filled: None, pages, _runs: None };
    space(process).map(process, at, len, content, |mapping| sharing.apply(mapping))
}

/// The file gets its memory now, so that a program with a mapping never faults for want of it.
pub fn map_memory_file(
    process: Process,
    at: At,
    file: File,
    len: u64,
    offset: u64,
    access: u8,
    sharing: Sharing,
) -> Option<u64> {
    let len = whole_pages(len).filter(|_| offset.is_multiple_of(PAGE))?;
    file.reserve(offset.checked_add(len)?)?;
    let content = Content::MemoryFile { file: Shared::new(file), offset };
    space(process).map(process, at, len, content, |mapping| {
        mapping.access = access | READ;
        sharing.apply(mapping);
    })
}

pub fn map_sound(process: Process, at: At, device: &Device, len: u64, access: u8) -> Option<u64> {
    let len = whole_pages(len)?;
    space(process).map_frames(process, at, len, access, |_, at| device.page(at / PAGE))
}

pub fn map_graphics(process: Process, at: At, node: &Node, len: u64, offset: u64, access: u8) -> Option<u64> {
    let len = whole_pages(len)?.min(node.bytes_at(offset));
    space(process).map_frames(process, at, len, access, |_, at| node.page_at(offset, at / PAGE))
}

pub fn map_guests(process: Process, at: At, handle: &guests::Handle, len: u64, offset: u64, access: u8) -> Option<u64> {
    let len = whole_pages(len)?;
    space(process).map_frames(process, at, len, access, |_, at| handle.page((offset + at) / PAGE))
}

/// The same pages twice, one behind the other, so that a program can write over the end of its ring.
pub fn map_ring(process: Process, len: u64) -> Option<u64> {
    let len = whole_pages(len)?;
    let frame_at = |start, offset: u64| match offset.checked_sub(len) {
        None => Frame::zeroed(),
        Some(offset) => Frame::shared(tables::translate(root_of(process), start + offset)?),
    };
    space(process).map_frames(process, ANYWHERE, len.checked_mul(2)?, READ | WRITE, frame_at)
}

pub fn map_named(process: Process, name: &[u8], size: u64) -> Option<u64> {
    let frames = shared_memory::open(name, size)?;
    let len = frames.len() as u64 * PAGE;
    let mut frames = frames.into_iter();
    space(process).map_frames(process, ANYWHERE, len, READ | WRITE, |_, _| frames.next())
}
