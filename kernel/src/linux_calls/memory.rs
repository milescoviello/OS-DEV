use super::errors::*;
use super::{Arguments, calls};
use crate::descriptors::programs::{self as open_files, Sort};
use crate::mappings::programs as mappings;
use crate::memory::PAGE;

const SHARED: u64 = 0x1;
const FIXED: u64 = 0x10;
const ANONYMOUS: u64 = 0x20;
const FIXED_IF_FREE: u64 = 0x10_0000;
const NO_FILE: i32 = -1;

fn mapped(address: u64) -> Result<u64, Errno> {
    if address == 0 { Err(ENOMEM) } else { Ok(address) }
}

fn map_zeros(a: &Arguments, len: u64) -> Result<u64, Errno> {
    let wanted = a.word(0);
    if a.flag(3, FIXED) {
        return mapped(mappings::mmap_fixed(wanted, len));
    }
    let is_possible = wanted != 0 && wanted.is_multiple_of(PAGE);
    let hinted = if is_possible { mappings::mmap_hint(wanted, len) } else { 0 };
    mapped(if hinted == 0 { mappings::mmap(len) } else { hinted })
}

fn map_memory_file(a: &Arguments, len: u64) -> Result<u64, Errno> {
    const WRITE: u64 = 2;
    const NO_WRITES: u32 = 8;
    let (number, offset, is_private) = (a.int(4), a.word(5), !a.flag(3, SHARED));
    if !is_private && a.flag(2, WRITE) && open_files::seal(number, 0).is_some_and(|seals| seals & NO_WRITES != 0) {
        return Err(EPERM);
    }
    mapped(mappings::mmap_memfd_ex(number, len, offset, a.int(2), is_private.into()))
}

fn map_file(a: &Arguments, len: u64) -> Result<u64, Errno> {
    let path = open_files::path_of(a.int(4)).ok_or(ENODEV)?;
    let at = Some(a.word(0)).filter(|&at| a.flag(3, FIXED) && at != 0);
    mappings::map_file_at(a.process()?, path.bytes(), at, len, a.word(5), a.flag(3, SHARED)).ok_or(ENOMEM)
}

fn map(a: &Arguments) -> Result<u64, Errno> {
    let len = Some(a.word(1)).filter(|len| (1..=i64::MAX as u64).contains(len)).ok_or(EINVAL)?;
    let number = a.int(4);
    let start = if a.flag(3, ANONYMOUS) {
        if number > NO_FILE {
            return Err(EINVAL);
        }
        map_zeros(a, len)?
    } else {
        match open_files::sort(number) {
            Some(Sort::Node | Sort::Memory) if a.flag(3, FIXED | FIXED_IF_FREE) => return Err(EINVAL),
            Some(Sort::Node) => return mapped(mappings::mmap_drm(number, len, a.word(5))),
            Some(Sort::Memory) => return map_memory_file(a, len),
            _ => map_file(a, len)?,
        }
    };
    mappings::mprotect(start, len, a.int(2));
    Ok(start)
}

fn done(result: i32) -> Result<(), Errno> {
    if result < 0 { Err(EINVAL) } else { Ok(()) }
}

fn change_end(a: &Arguments) -> u64 {
    let (now, wanted) = (mappings::sbrk(0), a.word(0));
    if wanted > now {
        mappings::sbrk((wanted - now).cast_signed());
    } else if wanted != 0 {
        mappings::set_break(wanted.max(mappings::heap_base()));
    }
    mappings::sbrk(0)
}

fn resize(a: &Arguments) -> Result<u64, Errno> {
    Some(mappings::mremap(a.word(0), a.word(1), a.word(2), a.int(3))).filter(|&start| start != u64::MAX).ok_or(ENOMEM)
}

calls! {
    mmap 9 |a| => map(a)?;
    mprotect 10 |a| => done(mappings::mprotect(a.word(0), a.word(1), a.int(2)))?;
    munmap 11 |a| => done(mappings::munmap(a.word(0), a.word(1)))?;
    brk 12 |a| => change_end(a);
    mremap 25 |a| => resize(a)?;
    msync 26 |a| => done(mappings::msync(a.word(0), a.word(1)))?;
    madvise 28 |a| => done(mappings::madvise(a.word(0), a.word(1), a.int(2)))?;
}
