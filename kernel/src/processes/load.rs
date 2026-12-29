use crate::files::{open_path::OpenPath, shared_pages::SharedPages};
use alloc::sync::Arc;
use alloc::vec::Vec;

use elf::{Image, Segment, USUAL_BASE};

use super::identity::Identity;
use super::stack::{self, Facts};
use crate::files::{self, Path};
use crate::mappings::image::{Fresh, Source};
use crate::mappings::layout::{LINUX, LINUX_IMAGE, LINUX_LINKER, Layout, NATIVE};
use crate::mappings::{EXECUTE, READ, WRITE};
use crate::memory::PAGE;
use crate::{log, random};

const LARGEST_COPIED: u64 = 16 << 20;
const HEADERS: u64 = 8192;

pub struct Loaded {
    pub memory: Fresh,
    pub entry: u64,
    pub stack: u64,
    pub heap_start: u64,
}

pub struct File {
    path: Arc<OpenPath>,
    pages: Option<Arc<SharedPages>>,
    size: u64,
    bytes: Vec<u8>,
}

pub fn copy(text: &[u8]) -> Option<Vec<u8>> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(text.len()).ok()?;
    copy.extend_from_slice(text);
    Some(copy)
}

fn read(path: &[u8], most: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(usize::try_from(most).ok()?).ok()?;
    bytes.resize(most as usize, 0);
    let len = files::read_at(path, 0, &mut bytes).ok()?;
    bytes.truncate(len);
    Some(bytes)
}

pub fn read_whole(path: &[u8]) -> Option<Vec<u8>> {
    let (status, _) = files::status(path, true).ok()?;
    if status.size <= LARGEST_COPIED { read(path, status.size) } else { None }
}

pub fn stored(bytes: &[u8]) -> &[u8] {
    let len = Image::parse(bytes, bytes.len() as u64).map_or(0, |image| image.stored_size());
    &bytes[..len as usize]
}

impl File {
    pub fn open(path: &[u8]) -> Option<Self> {
        let (status, _) = files::status(path, true).ok()?;
        let bytes = read(path, status.size.min(HEADERS))?;
        let path = Arc::new(OpenPath::new(path)?);
        let file = Self { pages: SharedPages::to_read(&path), path, size: status.size, bytes };
        file.image().is_some().then_some(file)
    }

    pub fn stored(&self) -> &[u8] {
        stored(&self.bytes)
    }

    fn image(&self) -> Option<Image<'_>> {
        Image::parse(&self.bytes, self.size).ok()
    }
}

fn access_of(segment: &Segment) -> u8 {
    let bits = [(elf::READ, READ), (elf::WRITE, WRITE), (elf::EXECUTE, EXECUTE)];
    let access = bits.iter().filter(|(bit, _)| segment.access & bit != 0).fold(0, |access, (_, own)| access | own);
    if access == 0 { READ } else { access }
}

fn copy_in(memory: &mut Fresh, image: &Image, bytes: &[u8], base: u64) -> Option<()> {
    for segment in image.segments(base) {
        let segment = segment.ok()?;
        let (access, pages) = (access_of(&segment), segment.pages_with_data());
        let zeros = pages.end..segment.pages().end;
        memory.add_pages(pages, access)?;
        memory.add_zeros(zeros, access)?;
        let start = usize::try_from(segment.offset).ok()?;
        memory.write(segment.address, bytes.get(start..start.checked_add(segment.size_in_file as usize)?)?)?;
    }
    for relocation in image.relocations(base) {
        // What points outside of the program is damaged, and the program finds that out by itself.
        _ = memory.write(relocation.address, &relocation.value.to_le_bytes());
    }
    Some(())
}

fn map_in(memory: &mut Fresh, file: &File, base: u64, is_program: bool) -> Option<()> {
    for segment in file.image()?.segments(base) {
        let segment = segment.ok()?;
        let (access, pages) = (access_of(&segment), segment.pages_with_data());
        let before = segment.address % PAGE;
        if before != segment.offset % PAGE {
            return None;
        }
        memory.add_zeros(pages.end..segment.pages().end, access)?;
        if !pages.is_empty() {
            let offset = segment.offset - before;
            let filled = (segment.size > segment.size_in_file).then_some(before + segment.size_in_file);
            let source = Source { path: &file.path, pages: file.pages.as_ref(), offset, filled, is_program };
            memory.add_file(pages, access, &source)?;
        }
    }
    Some(())
}

fn add_stack(memory: &mut Fresh, layout: &Layout, content: &[u8]) -> Option<u64> {
    const READY: u64 = 8 * PAGE;
    let stack = &layout.stack;
    let start = stack.end.checked_sub(content.len() as u64)?;
    let ready = (start & !(PAGE - 1)).min(stack.end - READY);
    (ready > stack.start).then_some(())?;
    memory.add_zeros(stack.clone(), READ | WRITE)?;
    memory.add_pages(ready..stack.end, READ | WRITE)?;
    memory.write(start, content)?;
    Some(start)
}

pub fn native(bytes: &[u8]) -> Option<Loaded> {
    let image = Image::parse(bytes, bytes.len() as u64).ok()?;
    let mut memory = Fresh::new()?;
    let base = image.base(USUAL_BASE);
    copy_in(&mut memory, &image, bytes, base)?;
    let stack = add_stack(&mut memory, &NATIVE, &[])?;
    memory.add_time_page()?;
    Some(Loaded { memory, entry: image.entry(base), stack, heap_start: 0 })
}

fn find_linker(program: &[u8], linker: &[u8]) -> Option<File> {
    let path = Path::new(&[b"/disk2", linker]).ok()?;
    let found = File::open(path.bytes());
    if found.is_none() {
        log!(
            "[linuxabi] {} needs interpreter {}, which is missing",
            program.escape_ascii(),
            path.bytes().escape_ascii()
        );
    }
    found
}

pub fn linux(file: &File, who: &Identity, arguments: &[&[u8]], variables: &[&[u8]]) -> Option<Loaded> {
    let image = file.image()?;
    let own_base = image.base(LINUX_IMAGE);
    let own_entry = image.entry(own_base);
    let mut memory = Fresh::new()?;
    let (entry, base) = match image.interpreter() {
        Some(linker) => {
            let linker = find_linker(file.path.bytes(), linker)?;
            map_in(&mut memory, file, own_base, true)?;
            map_in(&mut memory, &linker, LINUX_LINKER, false)?;
            (linker.image()?.entry(LINUX_LINKER), LINUX_LINKER)
        }
        None => {
            map_in(&mut memory, file, own_base, true)?;
            (own_entry, own_base)
        }
    };
    let mut random = [0; 16];
    random::fill(&mut random);
    let facts = Facts {
        headers: image.headers(own_base),
        header_size: image.header_size(),
        header_count: image.header_count(),
        base,
        entry: own_entry,
        random,
        who,
    };
    let stack = add_stack(&mut memory, &LINUX, &stack::build(LINUX.stack.end, arguments, variables, &facts)?)?;
    let ends = image.segments(own_base).filter_map(|segment| Some(segment.ok()?.pages().end));
    Some(Loaded { memory, entry, stack, heap_start: ends.max()? })
}
