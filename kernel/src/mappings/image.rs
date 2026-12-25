use alloc::sync::Arc;

use super::*;
use crate::files::Path;
use crate::memory::space::fork as share_pages;
use crate::random;

/// A part of a program's file that its image asks for, or memory without a file.
pub struct Part<'a> {
    pub range: Range<u64>,
    pub access: u8,
    pub file: Option<Source<'a>>,
}

pub struct Source<'a> {
    pub path: &'a [u8],
    pub offset: u64,
    pub filled: u64,
}

pub fn add(process: Process, part: Part) -> Option<()> {
    let content = match part.file {
        None => Content::Zeros,
        Some(Source { path, offset, filled }) => {
            let path = Arc::new(Path::new(&[path]).ok()?);
            Content::File { path, offset, filled: Some(filled) }
        }
    };
    space(process).ranges.insert(Mapping::new(part.range, content, part.access)).ok()
}

/// Two programs seldom get the same addresses.
pub fn choose_first_address(process: Process) {
    const PLACES: u64 = 1 << 14;
    let mut number = [0; 2];
    random::fill(&mut number);
    space(process).first_choice = AREA.start + u64::from(u16::from_ne_bytes(number)) % PLACES * PAGE;
}

pub fn first_address(process: Process) -> u64 {
    space(process).first_choice
}

pub fn start(process: Process) {
    let before = core::mem::replace(&mut *space(process), Space::EMPTY);
    drop(before);
}

pub fn fork(child: Process, parent: Process) -> Option<()> {
    let copy = {
        let locked = space(parent);
        let is_shared = share_pages(root_of(child));
        // The parent's pages can no longer be written to without a copy.
        others_forget(parent);
        is_shared?;
        Space { ranges: locked.ranges.copy().ok()?, first_choice: locked.first_choice, ..Space::EMPTY }
    };
    *space(child) = copy;
    Some(())
}

/// The old mappings stay until the new program is ready, because it can turn out to be broken.
pub fn begin_exec(process: Process) {
    let mut space = space(process);
    space.write_back(process, &(0..u64::MAX));
    space.before_exec = Some(core::mem::replace(&mut space.ranges, Ranges::new()));
}

pub fn finish_exec(process: Process, is_started: bool) {
    let mut space = space(process);
    let Some(before) = space.before_exec.take() else { return };
    if is_started {
        space.locks_new = false;
    } else {
        space.ranges = before;
    }
}

/// Changes to shared files are written while the pages are still there.
pub fn end(process: Process) {
    supply::end(process);
    space(process).write_back(process, &(0..u64::MAX));
    start(process);
}
