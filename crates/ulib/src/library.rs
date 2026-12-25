use alloc::vec::Vec;
use core::ops::Range;

use elf::{EXECUTE, Image, WRITE};

use crate::files;
use crate::memory::{self, Mapping};

const PAGE: u64 = 4096;

pub struct Library {
    memory: Mapping,
    exports: Vec<(Vec<u8>, u64)>,
}

fn range(start: u64, len: u64) -> Option<Range<usize>> {
    let start = usize::try_from(start).ok()?;
    Some(start..start.checked_add(usize::try_from(len).ok()?)?)
}

/// The segments' addresses count from `PAGE`, because the parser refuses the first page.
fn copy_in(image: &Image, file: &[u8]) -> Option<Mapping> {
    const LARGEST: u64 = 16 << 20;
    let segments = || image.segments(PAGE);
    let end = segments().map(|segment| segment.ok().map(|segment| segment.pages().end)).max()??;
    let len = Some(end - PAGE).filter(|len| (1..=LARGEST).contains(len))?;
    let mut memory = Mapping::new(len as usize)?;
    for segment in segments() {
        let segment = segment.ok()?;
        let from = range(segment.offset, segment.size_in_file)?;
        memory
            .bytes_mut()
            .get_mut(range(segment.address - PAGE, segment.size_in_file)?)?
            .copy_from_slice(file.get(from)?);
    }
    Some(memory)
}

fn protect(image: &Image, memory: &Mapping) -> bool {
    image.segments(PAGE).flatten().all(|segment| {
        let write = if segment.access & WRITE != 0 { memory::WRITE } else { 0 };
        let execute = if segment.access & EXECUTE != 0 { memory::EXECUTE } else { 0 };
        let pages = segment.pages();
        range(pages.start - PAGE, pages.end - pages.start)
            .is_some_and(|pages| memory.protect_part(pages, memory::READ | write | execute))
    })
}

impl Library {
    pub fn open(path: &str, others: &[&Self]) -> Option<Self> {
        const LARGEST_FILE: usize = 256 << 10;
        let file = files::read_start(path, LARGEST_FILE)?;
        let library = elf::library::Library::parse(&file).ok()?;
        let mut memory = copy_in(library.image(), &file)?;
        let base = memory.start();
        let find = |name: &[u8]| others.iter().find_map(|other| other.address_of(name));
        for relocation in library.relocations(base, find) {
            let at = usize::try_from(relocation.address - base).ok()?;
            memory.bytes_mut().get_mut(at..at.checked_add(8)?)?.copy_from_slice(&relocation.value.to_le_bytes());
        }
        let exports = library.exports().map(|(name, address)| (name.to_vec(), base + address)).collect();
        protect(library.image(), &memory).then_some(Self { memory, exports })
    }

    pub fn address_of(&self, name: &[u8]) -> Option<u64> {
        let address = self.exports.iter().find(|(own, _)| own == name)?.1;
        (address - self.memory.start() < self.memory.bytes().len() as u64).then_some(address)
    }
}
