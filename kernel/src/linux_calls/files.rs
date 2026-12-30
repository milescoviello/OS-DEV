use alloc::format;
use alloc::vec::Vec;
use core::ffi::c_int;

use super::errors::*;
use super::owners::permit_new;
use super::paths::{self, FROM_CURRENT_DIRECTORY};
use super::permissions::{
    check, check_can, check_new, check_owner, check_path, check_removal, group_handed_on_to, own_new, rules_of,
};
use super::status::{Stat, Status, Statx};
use super::time::NS_PER_SECOND;
use super::{Arguments, calls, mounts};
use crate::descriptors::programs::{self as open_files, Sort, set_ends_at_exec, set_waits};
use crate::files::open_path::to_link_itself;
use crate::files::{self, Path, Time, binds, directory, shared_pages, volumes};
use crate::processes::capabilities::Capability::{ChangeRoot, IgnorePermissions, MakeDevices};
use crate::processes::identity::{self, READ, RUN, WRITE};
use crate::processes::trace::may_look_into;
use crate::processes::{Process, enter_directory, names};
use crate::storage::blocks;
use crate::timer::clock_chip;
use crate::user;

const NO_FOLLOW: u64 = 0x100;
const EMPTY_NAME: u64 = 0x1000;
const FOLLOWS_LINK: u64 = 0x400;

pub const WRITE_ONLY: u64 = 0o1;
pub const READ_AND_WRITE: u64 = 0o2;
const CREATE: u64 = 0o100;
const ONLY_NEW: u64 = 0o200;
const NOT_AS_OWN: u64 = 0o400;
const TRUNCATE: u64 = 0o1000;
pub const APPEND: u64 = 0o2000;
pub const FLUSHED: u64 = 0o10000;
pub const DO_NOT_WAIT: u64 = 0o4000;
pub const SIGNALS_CHANGES: u64 = 0x2000;
const DIRECTORY: u64 = 0o200_000;
const REFUSE_LINKS: u64 = 0o400_000;
const ONLY_THE_PLACE: u64 = 0o10_000_000;
const WITHOUT_NAME: u64 = 0o20_000_000;
pub const CLOSE_AT_EXEC: u64 = 0o2_000_000;

fn status(path: &Path, follows: bool) -> Result<Status, Errno> {
    let own = |process: Process| paths::own_descriptor(process.id(), path.bytes()).filter(|(_, rest)| rest.is_empty());
    if follows && let Some((number, _)) = Process::current().and_then(own) {
        return Status::of_open(number).map_err(|_| ENOENT);
    }
    if follows {
        Status::of_path(paths::as_followed(path.clone())?.bytes(), true)
    } else {
        Status::of_path(path.bytes(), false)
    }
}

fn change_root(a: &Arguments) -> Result<(), Errno> {
    let process = a.process()?;
    check_can(process, ChangeRoot)?;
    let path = paths::without_links(a.path(0)?)?;
    status(&path, true)?.is_directory().then_some(()).ok_or(ENOTDIR)?;
    check_path(process, &path, RUN)?;
    names(process).root.set(path);
    Ok(())
}

fn remove(process: Process, path: &Path, wants_directory: bool) -> Result<(), Errno> {
    check_removal(process, path)?;
    let is_directory = status(path, false)?.is_directory();
    match (is_directory, wants_directory) {
        (true, false) => Err(EISDIR),
        (false, true) => Err(ENOTDIR),
        _ => files::remove(path.bytes()).map_err(|_| if is_directory { ENOTEMPTY } else { EIO }),
    }
}

fn unlink(a: &Arguments) -> Result<(), Errno> {
    remove(a.process()?, &a.path(0)?, false)
}

fn unlink_at(a: &Arguments) -> Result<(), Errno> {
    const REMOVE_DIRECTORY: u64 = 0x200;
    remove(a.process()?, &a.path_at(0, 1)?, a.flag(2, REMOVE_DIRECTORY))
}

fn rename(process: Process, path: &Path, new: &Path, flags: u64) -> Result<(), Errno> {
    const KEEPS_EXISTING: u64 = 1;
    const EXCHANGES: u64 = 2;
    if !matches!(flags, 0 | KEEPS_EXISTING | EXCHANGES) {
        return Err(EINVAL);
    }
    check_removal(process, path)?;
    match status(new, false) {
        Ok(_) if flags == KEEPS_EXISTING => return Err(EEXIST),
        Ok(_) => check_removal(process, new)?,
        Err(error) if flags == EXCHANGES => return Err(error),
        Err(_) => check_new(process, new)?,
    }
    Ok(files::rename(path.bytes(), new.bytes(), flags as c_int)?)
}

fn make_directory(process: Process, path: &Path, permissions: u64) -> Result<(), Errno> {
    const USUAL: u64 = 0o755;
    const ALLOWED: u64 = 0o1777;
    const HANDS_ON_GROUP: u64 = 0o2000;
    if status(path, true).is_err() {
        check_new(process, path)?;
    }
    let Err(error) = files::make_directory(path.bytes()) else {
        let handed_on = group_handed_on_to(path).map_or(0, |_| HANDS_ON_GROUP);
        permit_new(process, path, permissions & ALLOWED | handed_on, USUAL);
        return Ok(());
    };
    if error == files::Error::Exists || status(path, true).is_ok() {
        return Err(EEXIST);
    }
    Err(why_not_made(path, error))
}

fn add_name(process: Process, old: &Path, new: &Path) -> Result<(), Errno> {
    status(old, false)?;
    check_new(process, new)?;
    files::add_name(old.bytes(), new.bytes()).map_err(|error| why_not_made(new, error))
}

fn why_not_made(path: &Path, error: files::Error) -> Errno {
    let parent = path.bytes().iter().rposition(|&byte| byte == b'/').map_or(0, |slash| slash.max(1));
    match error {
        files::Error::Exists => EEXIST,
        files::Error::Full => ENOSPC,
        _ => match files::status(&path.bytes()[..parent], true) {
            Err(_) => ENOENT,
            Ok((parent, _)) if !parent.is_directory() => ENOTDIR,
            Ok(_) => EPERM,
        },
    }
}

fn make_link(a: &Arguments, link: &Path) -> Result<(), Errno> {
    let process = a.process()?;
    check_new(process, link)?;
    files::make_link(link.bytes(), &a.text(0)?).map_err(|error| why_not_made(link, error))?;
    own_new(process, link)
}

/// This asks for whoever started the program, unless it is told to ask for whom the program acts.
fn check_access(a: &Arguments, status: &Status, wanted: u64, flags: u64) -> Result<(), Errno> {
    const ALL: u64 = 7;
    const AS_IT_ACTS: u64 = 0x200;
    if wanted & !ALL != 0 || flags & !(AS_IT_ACTS | NO_FOLLOW | EMPTY_NAME) != 0 {
        return Err(EINVAL);
    }
    let who = identity::of(a.process()?);
    check(&if flags & AS_IT_ACTS != 0 { who } else { who.as_real() }, status, wanted as u32)
}

fn new_time([seconds, ns]: [i64; 2], now: Time) -> Result<Option<Time>, Errno> {
    const NOW: i64 = 0x3FFF_FFFF;
    const LEAVE: i64 = 0x3FFF_FFFE;
    match ns {
        NOW => Ok(Some(now)),
        LEAVE => Ok(None),
        0..1_000_000_000 => Ok(Some(Time { seconds, ns: ns as u32 })),
        _ => Err(EINVAL),
    }
}

fn change_times(a: &Arguments) -> Result<(), Errno> {
    if a.word(3) & !(NO_FOLLOW | EMPTY_NAME) != 0 {
        return Err(EINVAL);
    }
    let name = if a.has(1) { Some(a.text(1)?) } else { None };
    let is_empty = name.as_ref().is_some_and(Vec::is_empty);
    if is_empty && !a.flag(3, EMPTY_NAME) {
        return Err(ENOENT);
    }
    let path = match name.filter(|_| !is_empty) {
        Some(_) if a.flag(3, NO_FOLLOW) => Some(to_link_itself(&a.path_at(0, 1)?)),
        Some(_) => Some(paths::behind_descriptor(a.path_at(0, 1)?)),
        None if a.int(0) == FROM_CURRENT_DIRECTORY => return Err(EFAULT),
        None => {
            open_files::sort(a.int(0)).ok_or(EBADF)?;
            open_files::path_of(a.int(0))
        }
    };
    let now = clock_chip::time();
    let [read, modified] = if a.has(2) {
        let [read, modified] = a.read::<[[i64; 2]; 2]>(2)?;
        [new_time(read, now)?, new_time(modified, now)?]
    } else {
        [Some(now); 2]
    };
    let Some(path) = path else { return Ok(()) };
    if a.has(2) || check_path(a.process()?, &path, WRITE).is_err() {
        check_owner(a.process()?, &path)?;
    }
    Ok(files::set_times(path.bytes(), read, modified)?)
}

fn change_times_as_before(a: &Arguments, path: &Path, times_at: usize, parts: i64) -> Result<(), Errno> {
    let [read, modified] = match a.has(times_at) {
        false => [clock_chip::time(); 2],
        true if parts == 0 => a.read::<[i64; 2]>(times_at)?.map(|seconds| Time { seconds, ns: 0 }),
        true => {
            let times = a.read::<[[i64; 2]; 2]>(times_at)?;
            times.iter().all(|[_, part]| (0..parts).contains(part)).then_some(()).ok_or(EINVAL)?;
            times.map(|[seconds, part]| Time { seconds, ns: (part * (NS_PER_SECOND / parts)) as u32 })
        }
    };
    if a.has(times_at) || check_path(a.process()?, path, WRITE).is_err() {
        check_owner(a.process()?, path)?;
    }
    Ok(files::set_times(path.bytes(), Some(read), Some(modified))?)
}

fn list_as_before(a: &Arguments) -> Result<usize, Errno> {
    const LENGTH: usize = 16;
    const KIND: usize = 18;
    let room = a.word(2) as u32 as usize;
    a.can_fill(1, room)?;
    let mut records = open_files::next_records(a.int(0), room).ok_or(EBADF)?.ok_or(ENOTDIR)?;
    let mut rest = &mut records[..];
    while rest.len() > KIND {
        let len = usize::from(u16::from_le_bytes([rest[LENGTH], rest[LENGTH + 1]]));
        let (record, after) = rest.split_at_mut_checked(len).ok_or(EIO)?;
        record[KIND..].rotate_left(1);
        rest = after;
    }
    if user::write(a.word(1), &records) { Ok(records.len()) } else { Err(EFAULT) }
}

fn enter(a: &Arguments, path: &Path) -> Result<(), Errno> {
    let resolved = binds::resolve(&files::links::settled(path, true)?)?;
    status(path, true)?.is_directory().then_some(()).ok_or(ENOTDIR)?;
    check_path(a.process()?, path, RUN)?;
    if !paths::is_made_by_the_kernel(&resolved) {
        directory::change(&resolved)?;
    }
    enter_directory(a.process()?, paths::without_links(path.clone())?.bytes());
    Ok(())
}

fn print_directory(a: &Arguments) -> Result<usize, Errno> {
    let room = a.len(1);
    let directory = names(a.process()?).directory.get();
    if !directory.is_empty() {
        status(&directory, false)?;
    }
    let seen = paths::as_seen_by_caller(&directory);
    let len = seen.len() + 1;
    if len > room {
        return Err(ERANGE);
    }
    if a.write_text(0, &seen) { Ok(len) } else { Err(EFAULT) }
}

fn status_at(a: &Arguments, flags_at: usize) -> Result<Status, Errno> {
    let name = a.text(1)?;
    let follows = !a.flag(flags_at, NO_FOLLOW) || name.ends_with(b"/");
    if !follows && let Ok(target) = target_in_proc(a, &name) {
        return Ok(Status::of_link(target.bytes()));
    }
    if follows
        && is_descriptor_of_other(a, &name)
        && let Ok(target) = target_in_proc(a, &name)
    {
        return Status::of_path(target.bytes(), true);
    }
    if !name.is_empty() {
        return status(&a.path_at(0, 1)?, follows);
    }
    if !a.flag(flags_at, EMPTY_NAME) {
        return Err(ENOENT);
    }
    if let Some(target) = target_of_open_link(a, a.int(0)) {
        return Ok(Status::of_link(target.bytes()));
    }
    if a.int(0) == FROM_CURRENT_DIRECTORY {
        return status(&paths::translate(a.process()?, b".")?, follows);
    }
    Status::of_open(a.int(0))
}

fn status_of_open(a: &Arguments) -> Result<Stat, Errno> {
    match target_of_open_link(a, a.int(0)) {
        Some(target) => Ok(Status::of_link(target.bytes()).stat()),
        None => Ok(Status::of_open(a.int(0))?.stat()),
    }
}

/// The links of a process are made when somebody asks, so no file system knows them.
fn target_of_open_link(a: &Arguments, number: c_int) -> Option<Path> {
    let link = open_files::path_of(number).filter(|_| open_files::is_link_itself(number))?;
    target_in_proc(a, link.bytes()).ok()
}

fn status_of(a: &Arguments, follows: bool) -> Result<Stat, Errno> {
    let name = a.text(0)?;
    if name.is_empty() {
        return Err(ENOENT);
    }
    let follows = follows || name.ends_with(b"/");
    match target_in_proc(a, &name) {
        Ok(target) if !follows => Ok(Status::of_link(target.bytes()).stat()),
        Ok(target) if is_descriptor_of_other(a, &name) => Ok(Status::of_path(target.bytes(), true)?.stat()),
        _ => Ok(status(&a.path(0)?, follows)?.stat()),
    }
}

fn is_descriptor_of_other(a: &Arguments, name: &[u8]) -> bool {
    let is_own = a.process().is_ok_and(|process| paths::in_own_proc(process.id(), name).is_some());
    !is_own && paths::in_proc(name).is_some_and(|(_, file)| file.starts_with(b"fd/"))
}

fn write_status(a: &Arguments, status: impl FnOnce() -> Result<Stat, Errno>) -> Result<(), Errno> {
    a.can_write::<Stat>(1)?;
    a.write(1, status()?)
}

fn target_in_proc(a: &Arguments, name: &[u8]) -> Result<Path, Errno> {
    let own = a.process()?;
    let path = |bytes: &[u8]| Path::new(&[bytes]).map_err(|_| ENOENT);
    let (process, file) = match paths::in_own_proc(own.id(), name) {
        Some(file) => (own, file),
        None => paths::in_proc(name).ok_or(ENOENT)?,
    };
    match file {
        b"exe" => path(&names(process).path.get()),
        b"cwd" => path(&names(process).directory.get()),
        b"root" => path(b"/"),
        _ => {
            let digits = file.strip_prefix(b"fd/").and_then(|digits| str::from_utf8(digits).ok()).ok_or(ENOENT)?;
            let number = digits.parse().map_err(|_| ENOENT)?;
            may_look_into(own, process).then_some(()).ok_or(EACCES)?;
            open_files::target_of(process, number).ok_or(ENOENT)
        }
    }
}

fn read_link(a: &Arguments, directory: c_int, name_at: usize) -> Result<usize, Errno> {
    let (process, name) = (a.process()?, a.text(name_at)?);
    if a.int(name_at + 2) <= 0 {
        return Err(EINVAL);
    }
    let is_in_sys = name.starts_with(b"/sys/");
    let mut target = Vec::new();
    let link;
    let of_open = if name.is_empty() { target_of_open_link(a, directory) } else { None };
    let whole = if let Some(target) = of_open.or_else(|| target_in_proc(a, &name).ok()) {
        link = target;
        link.bytes()
    } else {
        let path = paths::translate_at(process, directory, &name)?;
        let no_link = if name.is_empty() { ENOENT } else { EINVAL };
        let missing = |_| status(&path, false).err().unwrap_or(no_link);
        target.try_reserve_exact(Path::MOST).map_err(|_| ENOMEM)?;
        target.resize(Path::MOST, 0);
        let len = files::read_link(path.bytes(), &mut target).map_err(missing)?;
        &target[..len.min(Path::MOST)]
    };
    let seen = if is_in_sys { whole } else { paths::as_seen(whole) };
    if seen.is_empty() {
        return Err(ENOENT);
    }
    let len = seen.len().min(a.len(name_at + 2));
    if user::write(a.word(name_at + 1), &seen[..len]) { Ok(len) } else { Err(EFAULT) }
}

fn open_again(a: &Arguments, name: &[u8], flags: u64) -> Option<Result<c_int, Errno>> {
    let process = a.process().ok()?;
    let (number, _) = paths::own_descriptor(process.id(), name).filter(|(_, rest)| rest.is_empty())?;
    match open_files::sort(number)? {
        Sort::Socket(_) => Some(Err(ENXIO)),
        Sort::File => {
            if let Err(error) = check_open(process, &open_files::path_of(number)?, flags) {
                return Some(Err(error));
            }
            let kept = flags & (WRITE_ONLY | READ_AND_WRITE | TRUNCATE | APPEND | FLUSHED);
            Some(open_files::open(open_files::path_of(number)?.as_c(), own_flags(kept)).ok_or(ENOENT))
        }
        _ => {
            const DUPLICATE: c_int = 0;
            Some(open_files::control(number, DUPLICATE, 0).ok_or(EMFILE))
        }
    }
}

fn own_flags(flags: u64) -> c_int {
    use abi::{O_APPEND, O_CREAT, O_TRUNC, O_WRONLY};
    let pairs = [
        (WRITE_ONLY | READ_AND_WRITE, O_WRONLY as c_int),
        (CREATE, O_CREAT as c_int),
        (TRUNCATE, O_TRUNC as c_int),
        (APPEND, O_APPEND as c_int),
        (FLUSHED, open_files::FLUSHED),
    ];
    let own = pairs.iter().filter(|(linux, _)| flags & linux != 0).fold(0, |all, (_, own)| all | own);
    if flags & (WRITE_ONLY | READ_AND_WRITE) == WRITE_ONLY { own | open_files::NOT_TO_READ } else { own }
}

fn check_open(process: Process, path: &Path, flags: u64) -> Result<(), Errno> {
    let changes = flags & (WRITE_ONLY | READ_AND_WRITE | TRUNCATE) != 0;
    if flags & ONLY_THE_PLACE != 0 || identity::can(process, IgnorePermissions) && !changes {
        return Ok(());
    }
    let status = match status(path, true) {
        Err(_) if flags & CREATE != 0 => return check_new(process, path),
        status => status?,
    };
    if changes && paths::is_made_by_the_kernel(path.bytes()) && status.is_regular() && !status.can_be_written() {
        return Err(EACCES);
    }
    if let Some(disk) = path.bytes().strip_prefix(b"/dev/").filter(|_| changes).and_then(blocks::find) {
        if !disk.can_be_written() {
            return Err(EROFS);
        }
        if disk.is_in_use() {
            return Err(EBUSY);
        }
    }
    let reads = if flags & (WRITE_ONLY | READ_AND_WRITE) == WRITE_ONLY { 0 } else { READ };
    let writes = if changes { WRITE } else { 0 };
    check_path(process, path, reads | writes)
}

fn open_path(path: &Path, flags: u64, itself: Option<Status>, found: Option<Status>) -> Result<c_int, Errno> {
    let is_link_itself = itself.is_some_and(|itself| itself.is_link()) && flags & REFUSE_LINKS != 0;
    let opened = if is_link_itself { itself } else { found };
    if is_link_itself && flags & ONLY_THE_PLACE == 0 {
        return Err(ELOOP);
    }
    if flags & DIRECTORY != 0 && !opened.ok_or(ENOENT)?.is_directory() {
        return Err(ENOTDIR);
    }
    let changes = flags & (WRITE_ONLY | READ_AND_WRITE | CREATE | TRUNCATE) != 0 && flags & ONLY_THE_PLACE == 0;
    if changes && opened.is_some_and(|opened| opened.is_directory()) {
        return Err(EISDIR);
    }
    if flags & ONLY_THE_PLACE != 0 {
        opened.ok_or(ENOENT)?;
        return open_files::open_place(path, is_link_itself).ok_or(EMFILE);
    }
    if found.is_none() && flags & CREATE == 0 && !path.bytes().starts_with(b"/dev/") {
        return Err(ENOENT);
    }
    open_files::open(path.as_c(), own_flags(flags)).ok_or_else(|| match status(path, true) {
        Ok(_) if path.bytes() == b"/dev/dsp" => EBUSY,
        Ok(_) if open_files::has_free_number() => EACCES,
        Ok(_) => EMFILE,
        Err(_) => ENOENT,
    })
}

/// The reader and the writer wait here for each other. The pipe itself exists while one of them has it open.
fn open_pipe(path: &Path, flags: u64) -> Result<c_int, Errno> {
    let place = status(path, true)?;
    let key = alloc::format!("{:?}#{}", place.disk(), place.inode());
    let writes = match flags & (WRITE_ONLY | READ_AND_WRITE) {
        0 => false,
        WRITE_ONLY => true,
        _ => return open_files::open_both_ends(key.as_bytes()).ok_or(ENFILE),
    };
    let end = open_files::new_end(key.as_bytes(), writes).ok_or(ENFILE)?;
    let has_met = if flags & DO_NOT_WAIT == 0 { open_files::meets_other_end(&end) } else { end.has_met_other_end() };
    match has_met {
        false if flags & DO_NOT_WAIT == 0 => Err(EINTR),
        false if writes => Err(ENXIO),
        _ => open_files::add_end(end).ok_or(EMFILE),
    }
}

fn make_node(a: &Arguments, path: &Path, mode: u64, device: u64) -> Result<(), Errno> {
    const KIND: u64 = 0o170_000;
    const DISK: u64 = 0o060_000;
    const USUAL: u64 = 0o644;
    if status(path, false).is_ok() {
        return Err(EEXIST);
    }
    check_new(a.process()?, path)?;
    let made = match mode & KIND {
        0 | 0o100_000 => files::write(path.bytes(), &[]).map(|_| ()),
        0o010_000 => files::make_pipe(path.bytes()),
        0o140_000 => files::make_socket(path.bytes()),
        kind @ (0o020_000 | DISK) => {
            check_can(a.process()?, MakeDevices)?;
            files::make_device(path.bytes(), kind == DISK, volumes::major_and_minor(device))
        }
        0o040_000 => return Err(EPERM),
        _ => return Err(EINVAL),
    };
    made.map_err(|error| why_not_made(path, error))?;
    permit_new(a.process()?, path, mode, USUAL);
    Ok(())
}

fn create(a: &Arguments) -> Result<c_int, Errno> {
    open_as(a, FROM_CURRENT_DIRECTORY, &a.text(0)?, CREATE | TRUNCATE | WRITE_ONLY, a.word(1))
}

fn open(a: &Arguments, directory: i32, name_at: usize) -> Result<c_int, Errno> {
    open_as(a, directory, &a.text(name_at)?, a.word(name_at + 1), a.word(name_at + 2))
}

fn open_in_a_way(a: &Arguments) -> Result<c_int, Errno> {
    const LEN: usize = 24;
    const MOST: usize = 4096;
    const SAME_DISK: u64 = 1;
    const NO_LINKS_OF_PROC: u64 = 2;
    const NO_LINKS: u64 = 4;
    const STAYS_BELOW: u64 = 8;
    const ONLY_FROM_MEMORY: u64 = 0x20;
    if a.len(3) < LEN {
        return Err(EINVAL);
    }
    if a.len(3) > MOST || a.input(2, a.len(3))?[LEN..].iter().any(|&byte| byte != 0) {
        return Err(E2BIG);
    }
    let [flags, permissions, way] = a.read::<[u64; 3]>(2)?;
    let (way, is_only_from_memory) = (way & !ONLY_FROM_MEMORY, way & ONLY_FROM_MEMORY != 0);
    let (directory, name) = (a.int(0), a.text(1)?);
    let is_new = flags & (CREATE | WITHOUT_NAME) != 0;
    if way & !(SAME_DISK | NO_LINKS_OF_PROC | NO_LINKS | STAYS_BELOW) != 0
        || permissions & if is_new { !0o7777 } else { !0 } != 0
    {
        return Err(EINVAL);
    }
    if is_only_from_memory {
        return Err(EAGAIN);
    }
    if way != 0 {
        let process = a.process()?;
        let path = paths::translate_at(process, directory, &name)?;
        let (named, settled) = (paths::without_ups(path.clone())?, paths::without_links(path)?);
        if way & NO_LINKS != 0 && named.bytes() != settled.bytes()
            || way & (NO_LINKS | NO_LINKS_OF_PROC) != 0 && target_in_proc(a, &name).is_ok()
        {
            return Err(ELOOP);
        }
        let start = paths::without_links(paths::translate_at(process, directory, b".")?)?;
        let is_below = settled.bytes().strip_prefix(start.bytes()).is_some_and(|rest| matches!(rest, [] | [b'/', ..]));
        let is_elsewhere = || {
            let disk = |path: &Path| status(path, true).ok().map(|status| status.disk());
            disk(&settled).is_some_and(|other| Some(other) != disk(&start))
        };
        if way & STAYS_BELOW != 0 && (name.starts_with(b"/") || !is_below) || way & SAME_DISK != 0 && is_elsewhere() {
            return Err(EXDEV);
        }
    }
    open_as(a, directory, &name, flags, permissions)
}

pub fn open_program_side(a: &Arguments, number: c_int) -> Result<c_int, Errno> {
    let index = open_files::terminal_number(number).ok_or(ENOTTY)?;
    open_as(a, FROM_CURRENT_DIRECTORY, format!("/dev/pts/{index}").as_bytes(), a.word(2), 0)
}

fn open_as(a: &Arguments, directory: i32, name: &[u8], flags: u64, permissions: u64) -> Result<c_int, Errno> {
    if flags & WITHOUT_NAME != 0 {
        return Err(EOPNOTSUPP);
    }
    if name.is_empty() {
        return Err(ENOENT);
    }
    let number = if name == b"/dev/tty" {
        open_files::open_own_terminal().ok_or(ENXIO)?
    } else if flags & (ONLY_THE_PLACE | REFUSE_LINKS) == ONLY_THE_PLACE | REFUSE_LINKS
        && target_in_proc(a, name).is_ok()
    {
        open_files::open_place(&Path::new(&[name]).map_err(|_| ENAMETOOLONG)?, true).ok_or(EMFILE)?
    } else if let Some(number) = open_again(a, name, flags) {
        number?
    } else {
        const USUAL: u64 = 0o644;
        let name = if name == b"/dev/fd" { b"/dev/fd/" } else { name };
        let path = paths::without_ups(paths::translate_at(a.process()?, directory, name)?)?;
        let path = if flags & (REFUSE_LINKS | ONLY_THE_PLACE) == 0 { paths::as_followed(path)? } else { path };
        let itself = status(&path, false).ok();
        if itself.is_some() && flags & (CREATE | ONLY_NEW) == CREATE | ONLY_NEW {
            return Err(EEXIST);
        }
        let leads_on = itself.is_none_or(|itself| itself.is_link() || volumes::is_of_the_kernel(itself.disk()));
        let path = if leads_on { files::links::settled(&path, flags & REFUSE_LINKS == 0)? } else { path };
        if leads_on && paths::is_made_by_the_kernel(&path) && !paths::is_made_by_the_kernel(name) {
            return open_as(a, FROM_CURRENT_DIRECTORY, &path, flags, permissions);
        }
        check_open(a.process()?, &path, flags)?;
        let found = match itself {
            Some(link) if link.is_link() => match status(&path, true) {
                Err(ELOOP) if flags & REFUSE_LINKS == 0 => return Err(ELOOP),
                target => target.ok(),
            },
            _ => itself,
        };
        let device = found.and_then(|found| found.kind_and_number_of_device());
        if let Some((is_disk, number)) = device.filter(|_| flags & ONLY_THE_PLACE == 0)
            && !paths::is_made_by_the_kernel(&path)
        {
            if rules_of(&path)?.has_no_devices {
                return Err(EACCES);
            }
            let name = files::system::name_of_device(is_disk, number).ok_or(ENXIO)?;
            return open_as(a, FROM_CURRENT_DIRECTORY, &name, flags, permissions);
        }
        if flags & (WRITE_ONLY | READ_AND_WRITE) != 0 && shared_pages::is_running(path.bytes()) {
            return Err(ETXTBSY);
        }
        let is_new = flags & (CREATE | ONLY_THE_PLACE) == CREATE && found.is_none();
        match found {
            None if is_new && name.ends_with(b"/") => return Err(EISDIR),
            Some(found) if name.ends_with(b"/") && !found.is_directory() => return Err(ENOTDIR),
            _ => {}
        }
        let is_refused = flags & DIRECTORY != 0 || flags & (CREATE | ONLY_NEW) == CREATE | ONLY_NEW;
        let opens_pipe = flags & ONLY_THE_PLACE == 0 && found.is_some_and(|found| found.is_pipe());
        if is_new && !open_files::has_free_number() {
            return Err(EMFILE);
        }
        let number =
            if opens_pipe && !is_refused { open_pipe(&path, flags)? } else { open_path(&path, flags, itself, found)? };
        if let Some(terminal) = open_files::terminal_in_path(path.bytes()).filter(|_| flags & NOT_AS_OWN == 0) {
            a.process()?.adopt_terminal(terminal);
        }
        if is_new {
            permit_new(a.process()?, &path, permissions, USUAL);
        }
        number
    };
    if flags & DO_NOT_WAIT != 0 {
        set_waits(number, false);
    }
    if flags & CLOSE_AT_EXEC != 0 {
        set_ends_at_exec(number, true);
    }
    Ok(number)
}

fn list(a: &Arguments) -> Result<usize, Errno> {
    let room = Some(a.signed(2)).filter(|&room| room > 0).ok_or(EINVAL)? as usize;
    a.can_fill(1, room)?;
    if open_files::is_deleted(a.int(0)) {
        return Err(ENOENT);
    }
    let records = open_files::next_records(a.int(0), room).ok_or(EBADF)?.ok_or(ENOTDIR)?;
    if user::write(a.word(1), &records) { Ok(records.len()) } else { Err(EFAULT) }
}

fn volume_status(a: &Arguments, path: &Path) -> Result<(), Errno> {
    const EXT2: u64 = 0xEF53;
    const IN_MEMORY: u64 = 0x0102_1994;
    const MADE_BY_THE_KERNEL: u64 = 0x9FA0;
    const ABOUT_DEVICES: u64 = 0x6265_6572;
    const LONGEST_NAME: u64 = 255;
    const IS_VALID: u64 = 32;
    const SOME_READS_CHANGE_TIMES: u64 = 4096;
    const PAGE: u64 = 4096;
    status(path, true)?;
    let Some(space) = files::space(path.bytes()) else {
        let is_about_devices = path.bytes() == b"/sys" || path.bytes().starts_with(b"/sys/");
        let kind = if is_about_devices { ABOUT_DEVICES } else { MADE_BY_THE_KERNEL };
        return a.write(1, [kind, PAGE, 0, 0, 0, 0, 0, 0, LONGEST_NAME, PAGE, 0, 0, 0, 0, 0u64]);
    };
    let [blocks, free, inodes, free_inodes] =
        [space.blocks, space.free_blocks, space.inodes, space.free_inodes].map(u64::from);
    let size = space.block_size as u64;
    let kind = if files::is_in_memory(path.bytes()) { IN_MEMORY } else { EXT2 };
    let flags = IS_VALID | SOME_READS_CHANGE_TIMES | mounts::flags_of(rules_of(path)?);
    a.write(1, [kind, size, blocks, free, free, inodes, free_inodes, 0, LONGEST_NAME, size, flags, 0, 0, 0, 0u64])
}

calls! {
    open 2 |a| => open(a, FROM_CURRENT_DIRECTORY, 0)?;
    stat 4 |a| => write_status(a, || status_of(a, true))?;
    fstat 5 |a| => write_status(a, || status_of_open(a))?;
    lstat 6 |a| => write_status(a, || status_of(a, false))?;
    access 21 |a| => check_access(a, &status(&a.path(0)?, true)?, a.word(1), 0)?;
    getcwd 79 |a| => print_directory(a)?;
    chdir 80 |a| => enter(a, &paths::without_ups(a.path(0)?)?)?;
    fchdir 81 |a| => enter(a, &open_files::path_of(a.int(0)).ok_or(EBADF)?)?;
    rename 82 |a| => rename(a.process()?, &a.path(0)?, &a.path(1)?, 0)?;
    mkdir 83 |a| => make_directory(a.process()?, &a.path(0)?, a.word(1))?;
    rmdir 84 |a| => remove(a.process()?, &a.path(0)?, true)?;
    link 86 |a| => add_name(a.process()?, &a.path(0)?, &a.path(1)?)?;
    unlink 87 |a| => unlink(a)?;
    symlink 88 |a| => make_link(a, &a.path(1)?)?;
    readlink 89 |a| => read_link(a, FROM_CURRENT_DIRECTORY, 0)?;
    truncate 76 |a| => {
        let (path, size) = (a.path(0)?, u64::try_from(a.signed(1)).map_err(|_| EINVAL)?);
        check_path(a.process()?, &path, WRITE)?;
        files::resize(path.bytes(), size)?;
    };
    creat 85 |a| => create(a)?;
    chroot 161 |a| => change_root(a)?;
    statfs 137 |a| => volume_status(a, &a.path(0)?)?;
    fstatfs 138 |a| => volume_status(a, &open_files::path_of(a.int(0)).ok_or(EBADF)?)?;
    getdents 78 |a| => list_as_before(a)?;
    utime 132 |a| => change_times_as_before(a, &paths::behind_descriptor(a.path(0)?), 1, 0)?;
    utimes 235 |a| => change_times_as_before(a, &paths::behind_descriptor(a.path(0)?), 1, 1_000_000)?;
    futimesat 261 |a| => change_times_as_before(a, &paths::behind_descriptor(a.path_at(0, 1)?), 2, 1_000_000)?;
    getdents64 217 |a| => list(a)?;
    openat 257 |a| => open(a, a.int(0), 1)?;
    openat2 437 |a| => open_in_a_way(a)?;
    mkdirat 258 |a| => make_directory(a.process()?, &a.path_at(0, 1)?, a.word(2))?;
    newfstatat 262 |a| => { a.can_write::<Stat>(2)?; a.write(2, status_at(a, 3)?.stat())? };
    unlinkat 263 |a| => unlink_at(a)?;
    mknod 133 |a| => make_node(a, &a.path(0)?, a.word(1), a.word(2) as u32 as u64)?;
    mknodat 259 |a| => make_node(a, &a.path_at(0, 1)?, a.word(2), a.word(3) as u32 as u64)?;
    renameat 264 |a| => rename(a.process()?, &a.path_at(0, 1)?, &a.path_at(2, 3)?, 0)?;
    linkat 265 |a| => {
        let is_open = a.flag(4, EMPTY_NAME) && a.text(1)?.is_empty();
        let old = if is_open { open_files::path_of(a.int(0)).ok_or(EBADF)? } else { a.path_at(0, 1)? };
        let old = if a.flag(4, FOLLOWS_LINK) { files::links::settled(&old, true)? } else { old };
        add_name(a.process()?, &old, &a.path_at(2, 3)?)?;
    };
    symlinkat 266 |a| => make_link(a, &a.path_at(1, 2)?)?;
    readlinkat 267 |a| => read_link(a, a.int(0), 1)?;
    faccessat 269 |a| => check_access(a, &status(&a.path_at(0, 1)?, true)?, a.word(2), 0)?;
    faccessat2 439 |a| => check_access(a, &status_at(a, 3)?, a.word(2), a.word(3))?;
    utimensat 280 |a| => change_times(a)?;
    renameat2 316 |a| => rename(a.process()?, &a.path_at(0, 1)?, &a.path_at(2, 3)?, a.word(4))?;
    statx 332 |a| => { a.can_write::<Statx>(4)?; a.write(4, status_at(a, 2)?.statx())? };
}
