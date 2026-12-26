use super::*;
use crate::files::open_path::OpenPath;
use crate::files::{self, Path};
use crate::lock::with_interrupts;
use crate::memory::tables::{self, PRESENT};
use crate::user;

const ELF_HEADER: usize = 64;
const PROGRAM_HEADER: usize = 56;
const LOADED: u32 = 1;
const MOST_HEADERS: u16 = 64;

fn read<const SIZE: usize>(path: &Path, offset: u64) -> Option<[u8; SIZE]> {
    let mut bytes = [0; SIZE];
    let len = with_interrupts(|| files::read_at(path.bytes(), offset, &mut bytes)).ok()?;
    (len == SIZE).then_some(bytes)
}

fn number(bytes: &[u8], at: usize) -> u64 {
    bytes[at..].first_chunk().map_or(0, |bytes| u64::from_le_bytes(*bytes))
}

fn small_number(bytes: &[u8], at: usize) -> u16 {
    bytes[at..].first_chunk().map_or(0, |bytes| u16::from_le_bytes(*bytes))
}

/// Disassemblers want the address that a library gives the byte, which differs from its place in the file.
fn library_address(path: &Path, offset: u64) -> Option<u64> {
    const FIRST_HEADER: usize = 0x20;
    const HEADER_SIZE: usize = 0x36;
    const HEADERS: usize = 0x38;
    let header = read::<ELF_HEADER>(path, 0)?;
    let (size, count) = (small_number(&header, HEADER_SIZE), small_number(&header, HEADERS));
    let is_right = header.starts_with(b"\x7FELF\x02") && usize::from(size) >= PROGRAM_HEADER && count <= MOST_HEADERS;
    is_right.then_some(())?;
    (0..count).find_map(|index| {
        let at = number(&header, FIRST_HEADER).checked_add(u64::from(index) * u64::from(size))?;
        let part = read::<PROGRAM_HEADER>(path, at)?;
        let [start, address, _, len] = [0x08, 0x10, 0x18, 0x20].map(|at| number(&part, at));
        let is_inside = number(&part, 0) as u32 == LOADED && offset.checked_sub(start).is_some_and(|at| at < len);
        is_inside.then(|| address.wrapping_add(offset - start))
    })
}

fn is_present(address: u64) -> bool {
    tables::entry(address) & PRESENT != 0
}

/// Read-only pages must still hold what is in their file. If they do not, the kernel broke them.
fn compare_with_file(path: &Path, offset: u64, address: u64) -> Option<()> {
    const LEN: u64 = 16;
    (is_present(address) && is_present(address + LEN - 1)).then_some(())?;
    let on_disk = read::<{ LEN as usize }>(path, offset)?;
    let mut in_memory = [0; LEN as usize];
    user::read(address, &mut in_memory).then_some(())?;
    if in_memory == on_disk {
        log!("[fault]   its bytes are those of the file");
    } else {
        log!("[fault]   ITS BYTES DIFFER FROM THE FILE: {in_memory:02x?} in memory, {on_disk:02x?} on the disk");
    }
    Some(())
}

fn describe_neighbours(process: Process, address: u64) {
    let space = space(process);
    let mappings = space.ranges.all();
    let below = mappings.iter().rfind(|mapping| mapping.end <= address).map_or(0, |mapping| mapping.end);
    let above = mappings.iter().find(|mapping| mapping.start > address).map_or(0, |mapping| mapping.start);
    let count = mappings.len();
    log!("[fault] {address:x} is in no mapping: {count} of them, the one below ends at {below:x}, above {above:x}");
}

pub fn describe(address: u64) {
    let Some(process) = Process::current() else { return };
    let found = space(process).ranges.find(address).cloned();
    let Some(mapping) = found else { return describe_neighbours(process, address) };
    let (start, end, access) = (mapping.start, mapping.end, mapping.access);
    let Content::File { path, offset, .. } = &mapping.content else {
        return log!("[fault] {address:x} is in memory without a file, {start:x}-{end:x} access={access}");
    };
    let offset = offset + (address - start);
    log!("[fault] {address:x} is in {:?} at offset {offset:x}, {start:x}-{end:x} access={access}", path.name().as_c());
    if let Some(library_address) = library_address(path, offset) {
        log!("[fault]   objdump --start-address={library_address:#x} shows it");
    }
    if !mapping.allows(WRITE) {
        compare_with_file(path, offset, address);
    }
}

/// For the threads of any process: where in which file an address is.
pub fn place_of(process: Process, address: u64) -> Option<(alloc::sync::Arc<OpenPath>, u64)> {
    let space = space(process);
    let mapping = space.ranges.find(address)?;
    match &mapping.content {
        Content::File { path, offset, .. } => Some((path.clone(), offset + (address - mapping.start))),
        _ => None,
    }
}

/// `tests/run-fault-vaddr-test.sh` compares the answer with what `readelf` says about the same library.
pub fn test_library_address() {
    const LIBRARY: &[u8] = b"/disk2/usr/lib64/firefox/libxul.so";
    const OFFSET: u64 = 0x8CB_C3A0;
    match Path::new(&[LIBRARY]).ok().and_then(|path| library_address(&path, OFFSET)) {
        Some(address) => log!("FAULTVADDR: {} fileoff={OFFSET:x} vaddr={address:x}", LIBRARY.escape_ascii()),
        None => log!("FAULTVADDR: FAILED -- no part of {} has offset {OFFSET:x}", LIBRARY.escape_ascii()),
    }
}
