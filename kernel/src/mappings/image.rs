use alloc::sync::Arc;

use super::layout::Layout;
use super::*;
use crate::files::open_path::OpenPath;
use crate::files::shared_pages::{Running, SharedPages};
use crate::memory::frames::Frame;
use crate::memory::space::{self as address_space, fork as share_pages};
use crate::memory::{tables, time_page, window};
use crate::random;

const HAS_SAME_ADDRESSES: u32 = 0x4_0000;

pub struct Fresh {
    root: u64,
    ranges: Ranges,
}

impl Drop for Fresh {
    fn drop(&mut self) {
        address_space::destroy(self.root);
    }
}

pub struct Source<'a> {
    pub path: &'a Arc<OpenPath>,
    pub pages: Option<&'a Arc<SharedPages>>,
    pub offset: u64,
    pub filled: Option<u64>,
    pub is_program: bool,
}

impl Fresh {
    pub fn new() -> Option<Self> {
        Some(Self { root: address_space::create()?, ranges: Ranges::new() })
    }

    pub fn add_zeros(&mut self, range: Range<u64>, access: u8) -> Option<()> {
        if range.is_empty() {
            return Some(());
        }
        self.ranges.insert(Mapping::new(range, Content::Zeros, access)).ok()
    }

    pub fn add_file(&mut self, range: Range<u64>, access: u8, source: &Source) -> Option<()> {
        let content = Content::File {
            path: source.path.clone(),
            offset: source.offset,
            filled: source.filled,
            pages: source.pages.cloned(),
            _runs: source.pages.filter(|_| source.is_program).map(Running::new),
        };
        self.ranges.insert(Mapping::new(range, content, access)).ok()
    }

    /// Two parts of a program can share a page.
    pub fn add_pages(&mut self, range: Range<u64>, access: u8) -> Option<()> {
        range.step_by(PAGE as usize).try_for_each(|page| {
            if let Some(present) = tables::translate(self.root, page) {
                return tables::map(self.root, page, present, page_flags(access));
            }
            let frame = Frame::zeroed()?;
            tables::map(self.root, page, frame.address(), page_flags(access))?;
            frame.into_address();
            Some(())
        })
    }

    /// Every program shares this page with the kernel, so none may bring its own there.
    pub fn add_time_page(&mut self) -> Option<()> {
        time_page::map_into(self.root)
    }

    pub fn write(&self, address: u64, bytes: &[u8]) -> Option<()> {
        let mut at = address;
        let mut rest = bytes;
        while !rest.is_empty() {
            let (part, after) = rest.split_at(rest.len().min((PAGE - at % PAGE) as usize));
            let to = window::<u8>(tables::translate(self.root, at)?);
            // SAFETY: the part ends with its page, and the program that owns the page does not run yet.
            unsafe { to.copy_from_nonoverlapping(part.as_ptr(), part.len()) };
            at += part.len() as u64;
            rest = after;
        }
        Some(())
    }

    /// Returns the root of what the process had before, which this CPU can still be using.
    pub fn give_to(mut self, process: Process) -> u64 {
        let mut space = space(process);
        space.write_back(process, &(0..u64::MAX));
        let ranges = core::mem::replace(&mut self.ranges, Ranges::new());
        let start = Layout::of(process).area.start;
        let has_same = process.personality() & HAS_SAME_ADDRESSES != 0;
        let first_choice = if has_same { start } else { start + random_distance() };
        let before = core::mem::replace(&mut *space, Space { ranges, first_choice, ..Space::EMPTY });
        let root = process.replace_root(core::mem::take(&mut self.root));
        drop(space);
        drop(before);
        root
    }
}

/// Two programs seldom get the same addresses.
fn random_distance() -> u64 {
    const PLACES: u64 = 1 << 14;
    let mut number = [0; 2];
    random::fill(&mut number);
    u64::from(u16::from_ne_bytes(number)) % PLACES * PAGE
}

pub fn first_address(process: Process) -> u64 {
    space(process).first_choice
}

pub fn fork(child: Process, parent: Process) -> Option<()> {
    child.replace_root(address_space::create()?);
    let copy = {
        let locked = space(parent);
        fault::fill_shared(parent, &locked)?;
        let is_shared = share_pages(root_of(child));
        // The parent's pages can no longer be written to without a copy.
        others_forget(parent);
        is_shared?;
        Space { ranges: locked.ranges.copy().ok()?, first_choice: locked.first_choice, ..Space::EMPTY }
    };
    *space(child) = copy;
    Some(())
}

/// Changes to shared files are written while the pages are still there.
pub fn end(process: Process) {
    supply::end(process);
    let before = {
        let mut space = space(process);
        space.write_back(process, &(0..u64::MAX));
        core::mem::replace(&mut *space, Space::EMPTY)
    };
    drop(before);
    let root = process.replace_root(0);
    process.wait_for_visitors();
    address_space::destroy(root);
}
