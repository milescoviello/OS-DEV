use alloc::string::String;
use core::fmt::Write;

use crypto::sha1::sha1;
use crypto::sha2::{sha256, sha512};

use super::{Arguments, calls};
use crate::descriptors::polling::Again;
use crate::descriptors::programs::path_of;
use crate::descriptors::{Refusal, set_times};
use crate::files::Extent;
use crate::files::{self, Path, binds, directory, overlay, records};
use crate::ipc::file_lock::{self, Owner, Place};
use crate::processes::rights::{READ, WRITE};
use crate::storage::{boot_volume, list, mount};
use crate::text::Hex;
use crate::{user, user_files};
use abi::{fiemap_extent, statvfs, statx};

const FROM_CURRENT_DIRECTORY: i64 = -100;
const EXISTS: i64 = -2;

/// The path of a file that is named relative to an open directory.
pub fn path_at(a: &Arguments, directory_at: usize, name_at: usize) -> Option<Path> {
    let (directory, name) = (a.signed(directory_at), a.path(name_at)?);
    if directory == FROM_CURRENT_DIRECTORY || name.bytes().starts_with(b"/") {
        return Some(name);
    }
    Path::inside(path_of(directory as i32)?.bytes(), name.bytes()).ok()
}

fn path_at_for(a: &Arguments, directory_at: usize, name_at: usize, access: u32) -> Option<Path> {
    path_at(a, directory_at, name_at).filter(|path| a.may_open(path, access))
}

fn list_directory(a: &Arguments) -> Option<usize> {
    const LONGEST_NAME: usize = 63;
    let mut is_whole = true;
    let len = a.print(1, a.len(2), |out| {
        let mut result = Ok(());
        let listed = files::list(b"", &mut |entry| {
            let slash = if entry.is_directory && !entry.name.ends_with(b"/") { "/" } else { "" };
            let name = &entry.name[..entry.name.len().min(LONGEST_NAME)];
            result = write!(out, "{}{slash} {}", String::from_utf8_lossy(name), entry.size);
            let (date, time) = entry.date_and_time;
            if date != 0 && result.is_ok() {
                let (year, month, day) = ((date >> 9) + 1980, date >> 5 & 15, date & 31);
                let (hour, minute) = (time >> 11 & 31, time >> 5 & 63);
                result = write!(out, "  {year:04}-{month:02}-{day:02} {hour:02}:{minute:02}");
            }
            result = result.and_then(|()| out.write_str("\n"));
            result.is_ok()
        });
        is_whole = listed.is_ok();
        result
    })?;
    if is_whole {
        return Some(len);
    }
    a.write(1, 0u8)?;
    Some(0)
}

fn make_directory(path: &Path) -> i64 {
    match files::make_directory(path.bytes()) {
        Ok(()) => 0,
        Err(files::Error::Exists) => EXISTS,
        Err(_) => -1,
    }
}

fn enter(a: &Arguments, path: &Path) -> Option<()> {
    a.may_open(path, READ).then_some(())?;
    directory::change(&binds::resolve(path.bytes()).ok()?).ok()?;
    crate::processes::enter_directory(a.process?, path.bytes());
    Some(())
}

fn print_hash<const LEN: usize>(a: &Arguments, hash: impl FnOnce(&[u8]) -> [u8; LEN]) -> Option<()> {
    let room = 2 * LEN + 1;
    (a.small_len(2)? >= room).then_some(())?;
    let hash = hash(&super::packed_files::read_whole(a.path(0)?.bytes())?);
    a.print(1, room, |out| write!(out, "{}", Hex(&hash)))?;
    Some(())
}

fn may_access(path: &Path, wanted: i32) -> Option<()> {
    const RUN: (i32, u32) = (1, 0o111);
    const WRITE_TO: (i32, u32) = (2, 0o222);
    const READ_FROM: (i32, u32) = (4, 0o444);
    let (status, _) = files::status(path.bytes(), true).ok()?;
    let is_allowed = |(bit, permissions): (i32, u32)| wanted & bit == 0 || status.mode & permissions != 0;
    [RUN, WRITE_TO, READ_FROM].into_iter().all(is_allowed).then_some(())
}

fn print_free(a: &Arguments) -> Option<usize> {
    let (free, total) = boot_volume::free_and_total_bytes();
    let print = |out: &mut dyn Write| writeln!(out, "  disk: {} KiB free / {} KiB total", free / 1024, total / 1024);
    a.print(1, a.small_len(2)?, print)
}

fn volume_status(a: &Arguments) -> Option<()> {
    const BLOCK: u64 = 512;
    const LONGEST_NAME: u64 = 255;
    files::status(a.path(0)?.bytes(), true).ok()?;
    let (free, total) = boot_volume::free_and_total_bytes();
    let (free, total) = (free / BLOCK, total / BLOCK);
    let status = statvfs {
        f_bsize: BLOCK,
        f_frsize: BLOCK,
        f_blocks: total,
        f_bfree: free,
        f_bavail: free,
        f_files: 0,
        f_ffree: 0,
        f_namemax: LONGEST_NAME,
    };
    a.write(1, status)
}

fn status_of(a: &Arguments, path: &Path, out_at: usize) -> Option<()> {
    a.can_write::<statx>(out_at)?;
    a.write(out_at, files::shown_status(path.bytes(), true)?)
}

/// Where the parts of a file are on its disk.
fn lock_file(a: &Arguments) -> Option<()> {
    let (path, owner) = (a.path(0)?, Owner::Process(a.process?.id()));
    file_lock::is_whole_lock(a.int(1)).then_some(())?;
    file_lock::lock_file(Place::File(path.bytes()), owner, a.int(1)).ok()
}

fn print_runs(a: &Arguments) -> Option<usize> {
    const MOST: usize = 64;
    const LAST: u32 = 1;
    let most = a.small_len(2).filter(|&most| most > 0)?;
    let path = a.path(0)?;
    let mut runs = [Extent { logical: 0, physical: 0, length: 0 }; MOST];
    let count = files::list_runs(path.bytes(), &mut runs[..most.min(MOST)])?;
    for (index, run) in runs[..count].iter().enumerate() {
        let fe_flags = if index + 1 == count { LAST } else { 0 };
        let (fe_logical, fe_physical, fe_length) = (run.logical, run.physical, run.length);
        let run = fiemap_extent { fe_logical, fe_physical, fe_length, fe_flags, _pad: 0 };
        a.write_nth(1, index, run)?;
    }
    Some(count)
}

fn copy_file(a: &Arguments) -> Option<usize> {
    const MOST: u64 = 4 << 20;
    let wanted = a.word(2);
    let most = if wanted == 0 { MOST } else { wanted.min(MOST) };
    let data = super::packed_files::read_start(a.path(0)?.bytes(), most as usize)?;
    files::write(a.path(1)?.bytes(), &data).ok()
}

fn mount_file(a: &Arguments) -> Option<usize> {
    const MOST: usize = 4 << 20;
    const LEAST: usize = 1024;
    let image = super::packed_files::read_start(a.path(0)?.bytes(), MOST)?;
    if image.len() > LEAST { mount::mount_image(image) } else { None }
}

fn wait_until_ready(a: &Arguments) -> Option<usize> {
    const MOST: i32 = 8;
    let count = Some(a.int(1)).filter(|count| (1..=MOST).contains(count))?;
    let mut names = alloc::vec::Vec::new();
    let mut address = a.word(0);
    for _ in 0..count {
        let name = user::text(address, Path::MOST)?;
        address += name.len() as u64 + 1;
        names.push(name);
    }
    let ready = || names.iter().position(|name| files::is_ready(name));
    super::descriptors::look_until(a.signed(2), false, |_| Again::Soon, ready)??.into()
}

calls! {
    SYS_list RPATH |a| => list_directory(a)?;
    SYS_getdents64 NOTHING |a| => { a.can_fill(0, a.len(1))?; records::getdents64(a.word(0), a.word(1), a.int(2)) };
    SYS_readfile RPATH |a| => read_file(a)?;
    SYS_writefile WPATH |a| => files::write(a.path_to_write(0)?.bytes(), &a.input(1, a.len(2))?);
    SYS_delete WPATH |a| => files::remove(a.path_to_write(0)?.bytes());
    SYS_unlinkat WPATH |a| => files::remove(path_at_for(a, 0, 1, WRITE)?.bytes());
    SYS_mkdir WPATH |a| => make_directory(&a.path_to_write(0)?);
    SYS_mkdirat WPATH |a| => make_directory(&path_at_for(a, 0, 1, WRITE)?);
    SYS_chdir RPATH |a| => enter(a, &a.path(0)?)?;
    SYS_fchdir RPATH |a| => enter(a, &path_of(a.int(0))?)?;
    SYS_getcwd RPATH |a| => a.fill(0, a.len(1), |out| crate::processes::write_directory(a.process?, out))?;
    SYS_tree RPATH |a| => a.print(1, a.small_len(2)?, |out| boot_volume::print_whole_tree(out))?;
    SYS_find RPATH |a| => { let wanted = a.text(0)?; a.print(1, a.small_len(2)?, |out| boot_volume::print_found(out, &wanted))? };
    SYS_sha1 RPATH |a| => print_hash(a, sha1)?;
    SYS_sha256 RPATH |a| => print_hash(a, sha256)?;
    SYS_sha512 RPATH |a| => print_hash(a, sha512)?;
    SYS_df RPATH |a| => print_free(a)?;
    SYS_statfs RPATH |a| => volume_status(a)?;
    SYS_statx RPATH |a| => status_of(a, &a.path(0)?, 1)?;
    SYS_fstatat RPATH |a| => status_of(a, &path_at(a, 0, 1)?, 2)?;
    SYS_access RPATH |a| => may_access(&a.path(0)?, a.int(1))?;
    SYS_faccessat2 RPATH |a| => may_access(&path_at(a, 0, 1)?, a.int(2))?;
    SYS_truncate WPATH |a| => files::resize(a.path_to_write(0)?.bytes(), a.word(1));
    SYS_utimens WPATH |a| => set_times(a.path_to_write(0)?.bytes(), a.signed(1), a.signed(2))?;
    SYS_utimensat WPATH |a| => set_times(path_at_for(a, 0, 1, WRITE)?.bytes(), a.signed(2), a.signed(3))?;
    SYS_chmod WPATH |a| => files::set_permissions(a.path_to_write(0)?.bytes(), a.word(1) as u16);
    SYS_fchmod WPATH |a| => files::set_permissions(path_of(a.int(0))?.bytes(), a.word(1) as u16);
    SYS_fchmodat WPATH |a| => files::set_permissions(path_at_for(a, 0, 1, WRITE)?.bytes(), a.word(2) as u16);
    SYS_chown WPATH |a| => files::set_owner(a.path_to_write(0)?.bytes(), a.signed(1), a.signed(2));
    SYS_fchown WPATH |a| => files::set_owner(path_of(a.int(0))?.bytes(), a.signed(1), a.signed(2));
    SYS_fchownat WPATH |a| => files::set_owner(path_at_for(a, 0, 1, WRITE)?.bytes(), a.signed(2), a.signed(3));
    SYS_symlink NOTHING |a| => files::make_link(a.path_to_write(0)?.bytes(), a.path(1)?.bytes());
    SYS_symlinkat WPATH |a| => files::make_link(path_at_for(a, 1, 2, WRITE)?.bytes(), a.path(0)?.bytes());
    SYS_readlink RPATH |a| => a.fill(1, a.len(2), |out| files::read_link(a.path_to_read(0)?.bytes(), out).ok())?;
    SYS_readlinkat RPATH |a| => a.fill(2, a.len(3), |out| files::read_link(path_at_for(a, 0, 1, READ)?.bytes(), out).ok())?;
    SYS_link NOTHING |a| => files::add_name(a.path(0)?.bytes(), a.path_to_write(1)?.bytes());
    SYS_linkat WPATH |a| => files::add_name(path_at(a, 0, 1)?.bytes(), path_at_for(a, 2, 3, WRITE)?.bytes());
    SYS_rename NOTHING |a| => files::rename(a.path(0)?.bytes(), a.path_to_write(1)?.bytes(), 0);
    SYS_renameat2 WPATH |a| => files::rename(a.path_to_write(0)?.bytes(), a.path_to_write(1)?.bytes(), a.int(2));
    SYS_flock RPATH |a| => lock_file(a)?;
    SYS_copy_file_range WPATH |a| => copy_file(a)?;
    SYS_fallocate WPATH |a| => { (a.int(1) & 2 != 0).then_some(())?; files::punch(a.path(0)?.bytes(), a.word(2), a.word(3)) };
    SYS_fiemap RPATH |a| => print_runs(a)?;
    SYS_setxattr WPATH |a| => files::set_attribute(a.path(0)?.bytes(), &a.text(1)?, &a.input(2, a.len(3))?);
    SYS_getxattr RPATH |a| => a.fill(2, a.len(3), |out| files::attribute(a.path(0)?.bytes(), &a.text(1)?, out).ok())?;
    SYS_listxattr RPATH |a| => a.fill(1, a.len(2), |out| files::list_attributes(a.path(0)?.bytes(), out).ok())?;
    SYS_removexattr WPATH |a| => files::remove_attribute(a.path(0)?.bytes(), &a.text(1)?);
    SYS_fsetxattr WPATH |a| => files::set_attribute(path_of(a.int(0))?.bytes(), &a.text(1)?, &a.input(2, a.len(3))?);
    SYS_fgetxattr RPATH |a| => a.fill(2, a.len(3), |out| files::attribute(path_of(a.int(0))?.bytes(), &a.text(1)?, out).ok())?;
    SYS_flistxattr RPATH |a| => a.fill(1, a.len(2), |out| files::list_attributes(path_of(a.int(0))?.bytes(), out).ok())?;
    SYS_fremovexattr WPATH |a| => files::remove_attribute(path_of(a.int(0))?.bytes(), &a.text(1)?);
    SYS_lsblk RPATH |a| => a.print(0, a.small_len(1)?, |out| list::print_all(out))?;
    SYS_mounts RPATH |a| => a.print(0, a.small_len(1)?, |out| mount::print_all(out))?;
    SYS_losetup RPATH |a| => mount_file(a)?;
    SYS_overlay NOTHING |a| => overlay::mount(a.path(0)?.bytes(), a.path(1)?.bytes());
    SYS_bind NOTHING |a| => binds::add(a.path(0)?.bytes(), a.path(1)?.bytes());
    SYS_unshare NOTHING |_a| => binds::unshare();
    SYS_fswait NOTHING waits |a| => wait_until_ready(a)?;
    SYS_fanotify_serve NOTHING |_a| => user_files::serve();
    SYS_fanotify_wait NOTHING |a| => wait_for_name(a)?;
    SYS_fanotify_provide NOTHING |a| => user_files::answer(&a.input(0, a.len(1))?);
}

/// Programs offer much more room than most files need.
fn read_file(a: &Arguments) -> Option<usize> {
    let path = a.path_to_read(0)?;
    let read = |out: &mut [u8], done: usize| match done {
        0 => files::read_once(path.bytes(), out),
        _ => files::read_at(path.bytes(), done as u64, out),
    };
    user::fill_in_parts(a.word(1), a.len(2), |out, done| read(out, done).map_err(|_| Refusal::Failed)).ok()
}

fn wait_for_name(a: &Arguments) -> Option<usize> {
    const LONGEST: usize = 80;
    let room = a.small_len(2).filter(|&room| room > 0)?;
    a.can_fill(1, room)?;
    let mut name = [0; LONGEST];
    let len = user_files::next_name(&mut name[..room.min(LONGEST)])?;
    user::write(a.word(1), &name[..len]).then_some(len)
}
