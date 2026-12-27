use super::errors::*;
use super::{Arguments, calls};
use crate::descriptors::programs::{self as open_files, Sort};
use crate::mappings::programs::{self as mappings, ANYWHERE, At};
use crate::memory::{PAGE, flush};

const SHARED: u64 = 0x1;
const FIXED: u64 = 0x10;
const ANONYMOUS: u64 = 0x20;
const FIXED_IF_FREE: u64 = 0x10_0000;
const NO_FILE: i32 = -1;

fn place(a: &Arguments) -> At {
    match a.word(0) {
        start if a.flag(3, FIXED_IF_FREE) => At::IfFree(start),
        start if a.flag(3, FIXED) => At::Exactly(start),
        _ => ANYWHERE,
    }
}

fn map_zeros(a: &Arguments, len: u64) -> Option<u64> {
    let map = |at| crate::mappings::map_zeros(a.process().ok()?, at, len, a.flag(3, SHARED));
    let wanted = a.word(0);
    let has_wish = !a.flag(3, FIXED | FIXED_IF_FREE) && wanted != 0 && wanted.is_multiple_of(PAGE);
    if has_wish { map(At::IfFree(wanted)).or_else(|| map(ANYWHERE)) } else { map(place(a)) }
}

fn is_sealed(number: i32) -> bool {
    const NO_WRITES: u32 = 8;
    open_files::seal(number, 0).is_some_and(|seals| seals & NO_WRITES != 0)
}

fn map(a: &Arguments) -> Result<u64, Errno> {
    const WRITE: u64 = 2;
    let len = Some(a.word(1)).filter(|len| (1..=i64::MAX as u64).contains(len)).ok_or(EINVAL)?;
    let (at, protection, number, offset, is_shared) = (place(a), a.int(2), a.int(4), a.word(5), a.flag(3, SHARED));
    let found = if a.flag(3, ANONYMOUS) {
        if number > NO_FILE {
            return Err(EINVAL);
        }
        map_zeros(a, len).inspect(|&start| _ = mappings::mprotect(start, len, protection))
    } else {
        match open_files::sort(number) {
            Some(Sort::Pcm { .. }) if offset != 0 => return Err(ENXIO),
            Some(Sort::Pcm { .. }) => mappings::map_sound(number, at, len, protection),
            Some(Sort::Node) => mappings::map_graphics(number, at, len, offset, protection),
            Some(Sort::Memory) if is_shared && a.flag(2, WRITE) && is_sealed(number) => return Err(EPERM),
            Some(Sort::Memory) => mappings::map_memory_file(number, at, len, offset, protection, is_shared),
            _ => {
                let path = open_files::file_of(number).ok_or(ENODEV)?;
                mappings::map_file_at(a.process()?, path, at, len, offset, is_shared)
                    .inspect(|&start| _ = mappings::mprotect(start, len, protection))
            }
        }
    };
    found.ok_or(if a.flag(3, FIXED_IF_FREE) { EEXIST } else { ENOMEM })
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

fn order_memory(command: u64) -> Result<i32, Errno> {
    const QUERY: u64 = 0;
    const ORDERS: u64 = 1 | 1 << 1 | 1 << 3;
    const REGISTERS: u64 = 1 << 2 | 1 << 4;
    match command {
        QUERY => Ok((ORDERS | REGISTERS) as i32),
        _ if command.is_power_of_two() && command & ORDERS != 0 => {
            // Each of the other processors takes an interrupt for this, which orders everything before it.
            if flush::others_forget() { Ok(0) } else { Err(EAGAIN) }
        }
        _ if command.is_power_of_two() && command & REGISTERS != 0 => Ok(0),
        _ => Err(EINVAL),
    }
}

calls! {
    membarrier 324 |a| => order_memory(a.word(0))?;
    mmap 9 |a| => map(a)?;
    mprotect 10 |a| => done(mappings::mprotect(a.word(0), a.word(1), a.int(2)))?;
    munmap 11 |a| => done(mappings::munmap(a.word(0), a.word(1)))?;
    brk 12 |a| => change_end(a);
    mremap 25 |a| => resize(a)?;
    msync 26 |a| => done(mappings::msync(a.word(0), a.word(1)))?;
    madvise 28 |a| => done(mappings::madvise(a.word(0), a.word(1), a.int(2)))?;
}
