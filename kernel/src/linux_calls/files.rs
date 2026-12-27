use alloc::vec::Vec;
use core::ffi::c_int;

use super::errors::*;
use super::owners::permit_new;
use super::paths::{self, FROM_CURRENT_DIRECTORY};
use super::status::{Stat, Status, Statx};
use super::time::now_seconds;
use super::{Arguments, calls};
use crate::descriptors::programs::{self as open_files, Sort, set_ends_at_exec, set_waits};
use crate::files::open_path::to_link_itself;
use crate::files::{self, Path, binds, directory};
use crate::processes::{Process, enter_directory, names};
use crate::{log, user};

const NO_FOLLOW: u64 = 0x100;
const EMPTY_NAME: u64 = 0x1000;

pub const WRITE_ONLY: u64 = 0o1;
pub const READ_AND_WRITE: u64 = 0o2;
const CREATE: u64 = 0o100;
const ONLY_NEW: u64 = 0o200;
const NOT_AS_OWN: u64 = 0o400;
const TRUNCATE: u64 = 0o1000;
pub const APPEND: u64 = 0o2000;
pub const FLUSHED: u64 = 0o10000;
pub const DO_NOT_WAIT: u64 = 0o4000;
const DIRECTORY: u64 = 0o200_000;
const REFUSE_LINKS: u64 = 0o400_000;
const ONLY_THE_PLACE: u64 = 0o10_000_000;
const WITHOUT_NAME: u64 = 0o20_000_000;
pub const CLOSE_AT_EXEC: u64 = 0o2_000_000;

fn status(path: &Path, follows: bool) -> Result<Status, Errno> {
    Status::of_path(path.bytes(), follows)
}

fn remove(path: &Path, wants_directory: bool) -> Result<(), Errno> {
    let is_directory = status(path, false)?.is_directory();
    match (is_directory, wants_directory) {
        (true, false) => Err(EISDIR),
        (false, true) => Err(ENOTDIR),
        _ => files::remove(path.bytes()).map_err(|_| if is_directory { ENOTEMPTY } else { EIO }),
    }
}

fn unlink(a: &Arguments) -> Result<(), Errno> {
    let name = a.text(0)?;
    match name.strip_prefix(b"/dev/shm/").filter(|name| !name.is_empty()) {
        Some(name) => Errno::from_linux(crate::memory_files::remove(name)).map(|_| ()),
        None => remove(&a.path(0)?, false),
    }
}

fn unlink_at(a: &Arguments) -> Result<(), Errno> {
    const REMOVE_DIRECTORY: u64 = 0x200;
    remove(&a.path_at(0, 1)?, a.flag(2, REMOVE_DIRECTORY))
}

fn rename(path: &Path, new: &Path, flags: u64) -> Result<(), Errno> {
    const KEEPS_EXISTING: u64 = 1;
    if flags & !KEEPS_EXISTING != 0 {
        return Err(EINVAL);
    }
    if flags & KEEPS_EXISTING != 0 && status(new, false).is_ok() {
        return Err(EEXIST);
    }
    files::rename(path.bytes(), new.bytes(), 0).map_err(|_| ENOENT)
}

fn make_directory(process: Process, path: &Path, permissions: u64) -> Result<(), Errno> {
    const USUAL: u64 = 0o755;
    let Err(error) = files::make_directory(path.bytes()) else {
        permit_new(process, path, permissions, USUAL);
        return Ok(());
    };
    if error == files::Error::Exists || status(path, true).is_ok() {
        return Err(EEXIST);
    }
    let parent = path.bytes().iter().rposition(|&byte| byte == b'/').unwrap_or(0);
    let has_parent = parent > 0 && files::status(&path.bytes()[..parent], true).is_ok();
    log!(
        "[linux] mkdir {} failed, and its parent {}",
        path.bytes().escape_ascii(),
        if has_parent { "exists" } else { "is missing" }
    );
    Err(if has_parent { EIO } else { ENOENT })
}

fn add_name(old: &Path, new: &Path) -> Result<(), Errno> {
    let shared = |path: &Path| path.bytes().strip_prefix(b"/dev/shm/").map(<[u8]>::to_vec);
    if let Some((old, new)) = shared(old).zip(shared(new)) {
        return Errno::from_linux(crate::memory_files::add_name(&old, &new)).map(|_| ());
    }
    files::add_name(old.bytes(), new.bytes()).map_err(|_| EPERM)
}

fn make_link(a: &Arguments, link: &Path) -> Result<(), Errno> {
    files::make_link(link.bytes(), &a.text(0)?).map_err(|error| match error {
        files::Error::Exists => EEXIST,
        files::Error::Full => ENOSPC,
        _ => EPERM,
    })
}

fn new_time([seconds, ns]: [i64; 2], now: i64) -> Result<Option<u32>, Errno> {
    const NOW: i64 = 0x3FFF_FFFF;
    const LEAVE: i64 = 0x3FFF_FFFE;
    match ns {
        NOW => Ok(u32::try_from(now).ok()),
        LEAVE => Ok(None),
        0..1_000_000_000 => Ok(u32::try_from(seconds).ok()),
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
    let now = now_seconds();
    let [read, modified] = if a.has(2) {
        let [read, modified] = a.read::<[[i64; 2]; 2]>(2)?;
        [new_time(read, now)?, new_time(modified, now)?]
    } else {
        [u32::try_from(now).ok(); 2]
    };
    let Some(path) = path else { return Ok(()) };
    files::set_times(path.bytes(), read, modified).map_err(|_| ENOENT)
}

fn enter(a: &Arguments, path: &Path, error: Errno) -> Result<(), Errno> {
    let resolved = binds::resolve(path.bytes()).map_err(|_| error)?;
    if paths::is_made_by_the_kernel(&resolved) {
        let (status, _) = files::status(&resolved, true).map_err(|_| error)?;
        status.is_directory().then_some(()).ok_or(ENOTDIR)?;
    } else {
        directory::change(&resolved).map_err(|_| error)?;
    }
    enter_directory(a.process()?, path.bytes());
    Ok(())
}

fn print_directory(a: &Arguments) -> Result<usize, Errno> {
    let room = Some(a.signed(1)).filter(|&room| room > 0).ok_or(EINVAL)? as usize;
    let directory = names(a.process()?).directory.get();
    let seen = paths::as_seen(&directory);
    let len = seen.len() + 1;
    if len > room {
        return Err(ERANGE);
    }
    if a.write_text(0, seen) { Ok(len) } else { Err(EFAULT) }
}

fn status_at(a: &Arguments, flags_at: usize) -> Result<Status, Errno> {
    let name = a.text(1)?;
    let follows = !a.flag(flags_at, NO_FOLLOW);
    if !follows && let Ok(target) = target_in_proc(a, &name) {
        return Ok(Status::of_link(target.bytes()));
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
    match target_in_proc(a, &name) {
        Ok(target) if !follows => Ok(Status::of_link(target.bytes()).stat()),
        _ => Ok(status(&a.path(0)?, follows)?.stat()),
    }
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
            let number = paths::own_descriptor(own.id(), name).filter(|(_, rest)| rest.is_empty());
            number.and_then(|(number, _)| open_files::target_of(number)).ok_or(ENOENT)
        }
    }
}

fn read_link(a: &Arguments, directory: c_int, name_at: usize) -> Result<usize, Errno> {
    let (process, name) = (a.process()?, a.text(name_at)?);
    let is_in_sys = name.starts_with(b"/sys/");
    let mut target = Vec::new();
    let link;
    let of_open = if name.is_empty() { target_of_open_link(a, directory) } else { None };
    let whole = if let Some(target) = of_open.or_else(|| target_in_proc(a, &name).ok()) {
        link = target;
        link.bytes()
    } else {
        let path = paths::translate_at(process, directory, &name)?;
        let missing = |_| if status(&path, false).is_ok() { EINVAL } else { ENOENT };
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

fn open_path(path: &Path, flags: u64) -> Result<c_int, Errno> {
    let found = status(path, false).ok();
    if found.is_some() && flags & (CREATE | ONLY_NEW) == CREATE | ONLY_NEW {
        return Err(EEXIST);
    }
    let is_link_itself = found.is_some_and(|found| found.is_link()) && flags & REFUSE_LINKS != 0;
    if is_link_itself && flags & ONLY_THE_PLACE == 0 {
        return Err(ELOOP);
    }
    if flags & DIRECTORY != 0 && !status(path, !is_link_itself)?.is_directory() {
        return Err(ENOTDIR);
    }
    if flags & ONLY_THE_PLACE != 0 {
        status(path, !is_link_itself)?;
        return open_files::open_place(path, is_link_itself).ok_or(EMFILE);
    }
    open_files::open(path.as_c(), own_flags(flags)).ok_or_else(|| match status(path, true) {
        Ok(_) if path.bytes() == b"/dev/dsp" => EBUSY,
        Ok(_) => EMFILE,
        Err(_) => ENOENT,
    })
}

/// The reader and the writer wait here for each other. The pipe itself exists while one of them has it open.
fn open_pipe(path: &Path, flags: u64) -> Result<c_int, Errno> {
    let key =
        alloc::format!("{}#{}", path.bytes()[..path.bytes().len().min(6)].escape_ascii(), status(path, true)?.inode());
    let writes = match flags & (WRITE_ONLY | READ_AND_WRITE) {
        0 => false,
        WRITE_ONLY => true,
        _ => return Err(EINVAL),
    };
    let end = open_files::new_end(key.as_bytes(), writes).ok_or(ENFILE)?;
    let has_met = if flags & DO_NOT_WAIT == 0 { open_files::meets_other_end(&end) } else { end.has_met_other_end() };
    match has_met {
        false if flags & DO_NOT_WAIT == 0 => Err(EINTR),
        false if writes => Err(ENXIO),
        _ => open_files::add_end(end).ok_or(EMFILE),
    }
}

fn make_node(a: &Arguments, path: &Path, mode: u64) -> Result<(), Errno> {
    const KIND: u64 = 0o170_000;
    const USUAL: u64 = 0o644;
    if status(path, false).is_ok() {
        return Err(EEXIST);
    }
    let made = match mode & KIND {
        0 | 0o100_000 => files::write(path.bytes(), &[]).map(|_| ()),
        0o010_000 => files::make_pipe(path.bytes()),
        0o140_000 => files::make_socket(path.bytes()),
        _ => return Err(EPERM),
    };
    made.map_err(|error| if error == files::Error::Full { ENOSPC } else { ENOENT })?;
    permit_new(a.process()?, path, mode, USUAL);
    Ok(())
}

fn create(a: &Arguments) -> Result<c_int, Errno> {
    open_as(a, FROM_CURRENT_DIRECTORY, &a.text(0)?, CREATE | TRUNCATE | WRITE_ONLY, a.word(1))
}

fn open(a: &Arguments, directory: i32, name_at: usize) -> Result<c_int, Errno> {
    open_as(a, directory, &a.text(name_at)?, a.word(name_at + 1), a.word(name_at + 2))
}

fn open_as(a: &Arguments, directory: i32, name: &[u8], flags: u64, permissions: u64) -> Result<c_int, Errno> {
    if flags & WITHOUT_NAME != 0 {
        return Err(EOPNOTSUPP);
    }
    let number = if name == b"/dev/tty" {
        open_files::open_own_terminal().ok_or(ENODEV)?
    } else if let Some(name) = name.strip_prefix(b"/dev/shm/").filter(|name| !name.is_empty()) {
        Errno::from_linux(open_files::open_shared(name, flags & CREATE != 0, flags & ONLY_NEW != 0))?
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
        let is_new = flags & (CREATE | ONLY_THE_PLACE) == CREATE && status(&path, true).is_err();
        let number = if flags & ONLY_THE_PLACE == 0 && status(&path, true).is_ok_and(|found| found.is_pipe()) {
            open_pipe(&path, flags)?
        } else {
            open_path(&path, flags)?
        };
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
    let records = open_files::next_records(a.int(0), room).ok_or(EBADF)?.ok_or(ENOTDIR)?;
    if user::write(a.word(1), &records) { Ok(records.len()) } else { Err(EFAULT) }
}

fn volume_status(a: &Arguments, path: &Path) -> Result<(), Errno> {
    const EXT2: u64 = 0xEF53;
    const MADE_BY_THE_KERNEL: u64 = 0x9FA0;
    const ABOUT_DEVICES: u64 = 0x6265_6572;
    const LONGEST_NAME: u64 = 255;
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
    a.write(1, [EXT2, size, blocks, free, free, inodes, free_inodes, 0, LONGEST_NAME, size, 0, 0, 0, 0, 0u64])
}

calls! {
    open 2 |a| => open(a, FROM_CURRENT_DIRECTORY, 0)?;
    stat 4 |a| => write_status(a, || status_of(a, true))?;
    fstat 5 |a| => write_status(a, || status_of_open(a))?;
    lstat 6 |a| => write_status(a, || status_of(a, false))?;
    access 21 |a| => { status(&a.path(0)?, true)?; };
    getcwd 79 |a| => print_directory(a)?;
    chdir 80 |a| => enter(a, &paths::without_ups(a.path(0)?)?, ENOENT)?;
    fchdir 81 |a| => enter(a, &open_files::path_of(a.int(0)).ok_or(EBADF)?, ENOTDIR)?;
    rename 82 |a| => rename(&a.path(0)?, &a.path(1)?, 0)?;
    mkdir 83 |a| => make_directory(a.process()?, &a.path(0)?, a.word(1))?;
    rmdir 84 |a| => remove(&a.path(0)?, true)?;
    link 86 |a| => add_name(&a.path(0)?, &a.path(1)?)?;
    unlink 87 |a| => unlink(a)?;
    symlink 88 |a| => make_link(a, &a.path(1)?)?;
    readlink 89 |a| => read_link(a, FROM_CURRENT_DIRECTORY, 0)?;
    truncate 76 |a| => files::resize(a.path(0)?.bytes(), a.word(1)).map_err(|_| ENOENT)?;
    creat 85 |a| => create(a)?;
    statfs 137 |a| => volume_status(a, &a.path(0)?)?;
    fstatfs 138 |a| => volume_status(a, &open_files::path_of(a.int(0)).ok_or(EBADF)?)?;
    getdents64 217 |a| => list(a)?;
    openat 257 |a| => open(a, a.int(0), 1)?;
    mkdirat 258 |a| => make_directory(a.process()?, &a.path_at(0, 1)?, a.word(2))?;
    newfstatat 262 |a| => { a.can_write::<Stat>(2)?; a.write(2, status_at(a, 3)?.stat())? };
    unlinkat 263 |a| => unlink_at(a)?;
    mknod 133 |a| => make_node(a, &a.path(0)?, a.word(1))?;
    mknodat 259 |a| => make_node(a, &a.path_at(0, 1)?, a.word(2))?;
    renameat 264 |a| => rename(&a.path_at(0, 1)?, &a.path_at(2, 3)?, 0)?;
    linkat 265 |a| => add_name(&a.path_at(0, 1)?, &a.path_at(2, 3)?)?;
    symlinkat 266 |a| => make_link(a, &a.path_at(1, 2)?)?;
    readlinkat 267 |a| => read_link(a, a.int(0), 1)?;
    faccessat 269 |a| => { status(&a.path_at(0, 1)?, true)?; };
    faccessat2 439 |a| => { status(&a.path_at(0, 1)?, !a.flag(3, NO_FOLLOW))?; };
    utimensat 280 |a| => change_times(a)?;
    renameat2 316 |a| => rename(&a.path_at(0, 1)?, &a.path_at(2, 3)?, a.word(4))?;
    statx 332 |a| => { a.can_write::<Statx>(4)?; a.write(4, status_at(a, 2)?.statx())? };
}
