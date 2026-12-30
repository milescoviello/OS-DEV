use super::errors::*;
use super::permissions::rules_of;
use super::{Arguments, calls};
use crate::descriptors::programs::{self as open_files, Sort};
use crate::mappings::heap;
use crate::mappings::programs::{self as mappings, ANYWHERE, At, NotResized, Sharing, Where};
use crate::memory::{PAGE, flush};
use crate::processes::Process;
use crate::user;

const SHARED: u64 = 0x1;
const FIXED: u64 = 0x10;
const ANONYMOUS: u64 = 0x20;
const STACK: u64 = 0x2_0000;
const FIXED_IF_FREE: u64 = 0x10_0000;

fn place(a: &Arguments) -> At {
    match a.word(0) {
        start if a.flag(3, FIXED_IF_FREE) => At::IfFree(start),
        start if a.flag(3, FIXED) => At::Exactly(start),
        _ => ANYWHERE,
    }
}

fn map_zeros(a: &Arguments, len: u64) -> Option<u64> {
    let map = |at| crate::mappings::map_zeros(a.process().ok()?, at, len, a.flag(3, SHARED), a.flag(3, STACK));
    let wanted = a.word(0);
    let has_wish = !a.flag(3, FIXED | FIXED_IF_FREE) && wanted != 0 && wanted.is_multiple_of(PAGE);
    if has_wish { map(At::IfFree(wanted)).or_else(|| map(ANYWHERE)) } else { map(place(a)) }
}

fn is_sealed(number: i32) -> bool {
    const NO_WRITES: u32 = 8;
    open_files::seal(number, 0).is_some_and(|seals| seals & NO_WRITES != 0)
}

/// Pages that a program shares with a file go back into it, so the file has to be open for that.
fn check_mapping(a: &Arguments) -> Result<(), Errno> {
    const PRIVATE: u64 = 0x2;
    const WRITE: u64 = 2;
    if !a.flag(3, SHARED | PRIVATE) || !a.word(5).is_multiple_of(PAGE) {
        return Err(EINVAL);
    }
    if a.flag(3, ANONYMOUS) {
        return Ok(());
    }
    let Sort::File = open_files::sort(a.int(4)).ok_or(EBADF)? else { return Ok(()) };
    let access = open_files::access(a.int(4)).ok_or(EBADF)?;
    match () {
        () if open_files::is_only_a_place(a.int(4)) => Err(EBADF),
        () if !access.may_read || a.flag(3, SHARED) && a.flag(2, WRITE) && !access.may_write => Err(EACCES),
        () => Ok(()),
    }
}

fn map(a: &Arguments) -> Result<u64, Errno> {
    const WRITE: u64 = 2;
    const RUN: u64 = 4;
    let len = Some(a.word(1)).filter(|len| (1..=i64::MAX as u64).contains(len)).ok_or(EINVAL)?;
    let (at, protection, number, offset, is_shared) = (place(a), a.int(2), a.int(4), a.word(5), a.flag(3, SHARED));
    check_mapping(a)?;
    let is_writable = || match open_files::sort(number) {
        Some(Sort::Memory) => !is_sealed(number),
        _ => open_files::access(number).is_some_and(|access| access.may_write),
    };
    let sharing = match is_shared {
        true if is_writable() => Sharing::ToWrite,
        true => Sharing::ToRead,
        false => Sharing::Private,
    };
    let found = if a.flag(3, ANONYMOUS) {
        map_zeros(a, len).inspect(|&start| _ = mappings::mprotect(start, len, protection))
    } else {
        match open_files::sort(number) {
            Some(Sort::Pcm { .. }) if offset != 0 => return Err(ENXIO),
            Some(Sort::Pcm { .. }) => mappings::map_sound(number, at, len, protection),
            Some(Sort::Camera) => return super::camera::map(a, number, at, len),
            Some(Sort::Guests) => mappings::map_guests(number, at, len, offset, protection),
            Some(Sort::Node) => mappings::map_graphics(number, at, len, offset, protection),
            Some(Sort::Memory) if is_shared && a.flag(2, WRITE) && is_sealed(number) => return Err(EPERM),
            Some(Sort::Memory) => mappings::map_memory_file(number, at, len, offset, protection, sharing),
            _ => {
                let path = open_files::file_of(number).ok_or(ENODEV)?;
                if a.flag(2, RUN) && rules_of(&path.name())?.runs_nothing {
                    return Err(EPERM);
                }
                mappings::map_file_at(a.process()?, path, at, len, offset, sharing)
                    .inspect(|&start| _ = mappings::mprotect(start, len, protection))
            }
        }
    };
    found.ok_or(if a.flag(3, FIXED_IF_FREE) { EEXIST } else { ENOMEM })
}

fn done(result: i32) -> Result<(), Errno> {
    if result < 0 { Err(EINVAL) } else { Ok(()) }
}

/// Libraries that print a backtrace ask this whether an address is mapped.
fn write_back(a: &Arguments) -> Result<(), Errno> {
    const SOON: u64 = 1;
    const FORGETS_COPIES: u64 = 2;
    const NOW: u64 = 4;
    let (start, how) = (a.word(0), a.word(2));
    let is_known = how & !(SOON | FORGETS_COPIES | NOW) == 0 && how & (SOON | NOW) != SOON | NOW;
    if !is_known || !start.is_multiple_of(PAGE) {
        return Err(EINVAL);
    }
    if mappings::msync(start, a.word(1)) < 0 { Err(ENOMEM) } else { Ok(()) }
}

fn resize(a: &Arguments) -> Result<u64, Errno> {
    const MAY_MOVE: u64 = 1;
    const TO_A_PLACE: u64 = 2;
    let to = match a.word(3) {
        0 => Where::Here,
        MAY_MOVE => Where::Anywhere,
        flags if flags == MAY_MOVE | TO_A_PLACE => Where::At(a.word(4)),
        _ => return Err(EINVAL),
    };
    mappings::resize(a.word(0), a.word(1), a.word(2), to).map_err(|refused| match refused {
        NotResized::Wrong => EINVAL,
        NotResized::NotThere => EFAULT,
        NotResized::NoRoom => ENOMEM,
    })
}

fn order_memory(command: u64) -> Result<i32, Errno> {
    const QUERY: u64 = 0;
    const ONLY_OWN: u64 = 1 << 3;
    const ORDERS: u64 = 1 | 1 << 1 | ONLY_OWN;
    const REGISTERS: u64 = 1 << 2 | 1 << 4;
    match command {
        QUERY => Ok((ORDERS | REGISTERS) as i32),
        _ if command.is_power_of_two() && command & ORDERS != 0 => {
            // Each of the other processors takes an interrupt for this, which orders everything before it.
            let own = Process::current().filter(|_| command == ONLY_OWN);
            let is_done = own.map_or_else(flush::others_forget, |own| flush::others_forget_pages_of(own.root()));
            if is_done { Ok(0) } else { Err(EAGAIN) }
        }
        _ if command.is_power_of_two() && command & REGISTERS != 0 => Ok(0),
        _ => Err(EINVAL),
    }
}

fn unlock(a: &Arguments) -> Result<(), Errno> {
    if a.word(1) == 0 {
        return Ok(());
    }
    if mappings::munlock(a.word(0), a.word(1)) < 0 { Err(ENOMEM) } else { Ok(()) }
}

fn protect(a: &Arguments) -> Result<(), Errno> {
    const KNOWN: u64 = 0x0300_000F;
    let (start, len, writes) = (a.word(0), a.word(1), a.flag(2, 2));
    if !start.is_multiple_of(PAGE) || a.word(2) & !KNOWN != 0 {
        return Err(EINVAL);
    }
    if len == 0 || mappings::mprotect(start, len, a.int(2)) >= 0 {
        return Ok(());
    }
    if !mappings::is_mapped(start, len) {
        return Err(ENOMEM);
    }
    Err(if writes && !mappings::may_be_written(start, len) { EACCES } else { EPERM })
}

fn advise(a: &Arguments) -> Result<(), Errno> {
    const KNOWN: [i32; 20] = [0, 1, 2, 3, 4, 8, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23];
    const JOIN: i32 = 25;
    let (start, len, advice) = (a.word(0), a.word(1), a.int(2));
    if !(KNOWN.contains(&advice) || advice == JOIN) || !start.is_multiple_of(PAGE) {
        return Err(EINVAL);
    }
    if len == 0 {
        return Ok(());
    }
    if !mappings::is_mapped(start, len) {
        return Err(ENOMEM);
    }
    done(mappings::madvise(start, len, advice))
}

fn lock(a: &Arguments, flags: u64) -> Result<(), Errno> {
    const ONLY_THOSE_THERE: u64 = 1;
    if flags & !ONLY_THOSE_THERE != 0 {
        return Err(EINVAL);
    }
    let (start, len) = (a.word(0), a.word(1));
    if len == 0 {
        return Ok(());
    }
    (mappings::mlock(start, len) >= 0).then_some(()).ok_or(ENOMEM)?;
    if flags & ONLY_THOSE_THERE == 0 {
        crate::mappings::bring_in(a.process()?, start, len).ok_or(ENOMEM)?;
    }
    Ok(())
}

fn lock_all(a: &Arguments) -> Result<(), Errno> {
    const NOW: u64 = 1;
    const LATER: u64 = 2;
    const ONLY_THOSE_THERE: u64 = 4;
    if a.word(0) == 0 || a.word(0) & !(NOW | LATER | ONLY_THOSE_THERE) != 0 {
        return Err(EINVAL);
    }
    (mappings::mlockall((a.word(0) & (NOW | LATER)) as i32) >= 0).then_some(()).ok_or(ENOMEM)
}

fn show_present(a: &Arguments) -> Result<(), Errno> {
    let (start, len) = (a.word(0), a.word(1));
    if !start.is_multiple_of(PAGE) {
        return Err(EINVAL);
    }
    user::prepare_write(a.word(2), len.div_ceil(PAGE)).then_some(()).ok_or(EFAULT)?;
    mappings::report_residency(a.process()?, start, len, a.word(2)).ok_or(ENOMEM)
}

calls! {
    mincore 27 |a| => show_present(a)?;
    mlock 149 |a| => lock(a, 0)?;
    munlock 150 |a| => unlock(a)?;
    mlockall 151 |a| => lock_all(a)?;
    munlockall 152 |_a| => done(mappings::munlockall())?;
    mlock2 325 |a| => lock(a, a.word(2))?;
    membarrier 324 |a| => order_memory(a.word(0))?;
    mmap 9 |a| => map(a)?;
    mprotect 10 |a| => protect(a)?;
    munmap 11 |a| => done(mappings::munmap(a.word(0), a.word(1)))?;
    brk 12 |a| => heap::move_end(a.process()?, a.word(0));
    mremap 25 |a| => resize(a)?;
    msync 26 |a| => write_back(a)?;
    madvise 28 |a| => advise(a)?;
}
