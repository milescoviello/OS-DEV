use super::errors::*;
use super::paths::behind_descriptor;
use super::{Arguments, calls};
use crate::descriptors::programs::{path_of, terminal_in_path};
use crate::files::open_path::to_link_itself;
use crate::files::{self, Path};
use crate::processes::Process;

const NOT_CHANGED: u32 = u32::MAX;
const PERMISSIONS: u64 = 0o7777;

fn is_root(id: u32) -> bool {
    id == 0 || id == NOT_CHANGED
}

/// There is one user, so a program can only become what it is.
fn stay_root(a: &Arguments, count: usize) -> Result<(), Errno> {
    (0..count).all(|at| is_root(a.word(at) as u32)).then_some(()).ok_or(EPERM)
}

fn set_groups(a: &Arguments) -> Result<(), Errno> {
    const GROUP: usize = size_of::<u32>();
    let groups = a.input(1, a.len(0).checked_mul(GROUP).ok_or(EINVAL)?)?;
    groups.as_chunks().0.iter().all(|&group| u32::from_le_bytes(group) == 0).then_some(()).ok_or(EPERM)
}

/// Every program may use every terminal, whoever it belongs to, and a login gives it to its user.
fn is_terminal(path: &Path) -> bool {
    terminal_in_path(path.bytes()).is_some()
}

fn change_owner(path: &Path, user: u64, group: u64) -> Result<(), Errno> {
    if is_terminal(path) {
        return Ok(());
    }
    files::status(path.bytes(), true).map_err(|_| ENOENT)?;
    let id = |id: u64| i64::from(id as i32);
    files::set_owner(path.bytes(), id(user), id(group)).map_err(|_| EPERM)
}

fn open_or_named(a: &Arguments, flags_at: usize) -> Result<Path, Errno> {
    const EMPTY_PATH: u64 = 0x1000;
    const NO_FOLLOW: u64 = 0x100;
    if a.flag(flags_at, EMPTY_PATH) && a.text(1)?.is_empty() {
        return path_of(a.int(0)).ok_or(EBADF);
    }
    let path = a.path_at(0, 1)?;
    Ok(if a.flag(flags_at, NO_FOLLOW) { to_link_itself(&path) } else { behind_descriptor(path) })
}

pub fn change_permissions(path: &Path, permissions: u64) -> Result<(), Errno> {
    if is_terminal(path) {
        return Ok(());
    }
    files::status(path.bytes(), true).map_err(|_| ENOENT)?;
    files::set_permissions(path.bytes(), (permissions & PERMISSIONS) as u16).map_err(|_| EPERM)
}

/// What the file system gives a new file already is not written again.
pub fn permit_new(process: Process, path: &Path, wanted: u64, usual: u64) {
    let permissions = wanted & PERMISSIONS & !process.umask();
    if permissions != usual {
        _ = files::set_permissions(path.bytes(), permissions as u16);
    }
}

/// The disks have no room for them, and programs that copy files ask.
fn no_attributes() -> Result<(), Errno> {
    Err(EOPNOTSUPP)
}

calls! {
    setxattr 188 |_a| => no_attributes()?;
    lsetxattr 189 |_a| => no_attributes()?;
    fsetxattr 190 |_a| => no_attributes()?;
    getxattr 191 |_a| => no_attributes()?;
    lgetxattr 192 |_a| => no_attributes()?;
    fgetxattr 193 |_a| => no_attributes()?;
    listxattr 194 |_a| => no_attributes()?;
    llistxattr 195 |_a| => no_attributes()?;
    flistxattr 196 |_a| => no_attributes()?;
    chmod 90 |a| => change_permissions(&behind_descriptor(a.path(0)?), a.word(1))?;
    fchmod 91 |a| => change_permissions(&path_of(a.int(0)).ok_or(EBADF)?, a.word(1))?;
    chown 92 |a| => change_owner(&behind_descriptor(a.path(0)?), a.word(1), a.word(2))?;
    fchown 93 |a| => change_owner(&path_of(a.int(0)).ok_or(EBADF)?, a.word(1), a.word(2))?;
    lchown 94 |a| => change_owner(&to_link_itself(&a.path(0)?), a.word(1), a.word(2))?;
    umask 95 |a| => a.process()?.change_umask(a.word(0) & 0o777);
    setuid 105 |a| => stay_root(a, 1)?;
    setgid 106 |a| => stay_root(a, 1)?;
    setreuid 113 |a| => stay_root(a, 2)?;
    setregid 114 |a| => stay_root(a, 2)?;
    getgroups 115 |_a| => ();
    setgroups 116 |a| => set_groups(a)?;
    setresuid 117 |a| => stay_root(a, 3)?;
    setresgid 119 |a| => stay_root(a, 3)?;
    setfsuid 122 |_a| => ();
    setfsgid 123 |_a| => ();
    fchownat 260 |a| => change_owner(&open_or_named(a, 4)?, a.word(2), a.word(3))?;
    fchmodat 268 |a| => change_permissions(&behind_descriptor(a.path_at(0, 1)?), a.word(2))?;
    fchmodat2 452 |a| => change_permissions(&open_or_named(a, 3)?, a.word(2))?;
}
