use super::errors::*;
use super::paths::{behind_descriptor, path_of_open};
use super::permissions::{check_owner, own_new};
use super::status::Status;
use super::{Arguments, calls};
use crate::descriptors::programs::{path_of, terminal_in_path};
use crate::descriptors::socket_programs as own;
use crate::files::open_path::to_link_itself;
use crate::files::{self, Path};
use crate::ipc::terminal;
use crate::processes::capabilities::Capability::{ChangeOwners, KeepSpecialRights};
use crate::processes::{Process, identity};

const NOT_CHANGED: u32 = u32::MAX;
const PERMISSIONS: u64 = 0o7777;

fn id(number: u64) -> Option<u32> {
    Some(number as u32).filter(|&number| number != NOT_CHANGED)
}

fn check_new_owner(process: Process, path: &Path, user: Option<u32>, group: Option<u32>) -> Result<(), Errno> {
    let who = identity::of(process);
    let is_own = |user| user == who.user.effective;
    let is_allowed = user.is_none_or(is_own) && group.is_none_or(|group| who.is_in(group));
    if who.can(ChangeOwners) {
        return Ok(());
    }
    if !is_allowed {
        return Err(EPERM);
    }
    check_owner(process, path)
}

/// A program must not get to run as its new owner. The group's bit means something else when the group cannot run it.
fn without_rights_of_owner(permissions: u16) -> u16 {
    const AS_USER: u16 = 0o4000;
    const AS_GROUP: u16 = 0o2000;
    const GROUP_RUNS: u16 = 0o010;
    let kept = permissions & !AS_USER;
    if kept & GROUP_RUNS != 0 { kept & !AS_GROUP } else { kept }
}

fn change_owner(process: Process, path: &Path, user: u64, group: u64) -> Result<(), Errno> {
    let (user, group) = (id(user), id(group));
    check_new_owner(process, path, user, group)?;
    if let Some(index) = terminal_in_path(path.bytes()) {
        terminal::change_owner(index as usize, |owner| {
            (owner.user, owner.group) = (user.unwrap_or(owner.user), group.unwrap_or(owner.group));
        });
        return Ok(());
    }
    let (status, _) = files::status(path.bytes(), true)?;
    let number = |id: Option<u32>| id.map_or(-1, i64::from);
    files::set_owner(path.bytes(), number(user), number(group)).map_err(|_| EPERM)?;
    let permissions = status.mode as u16 & PERMISSIONS as u16;
    let kept = without_rights_of_owner(permissions);
    if status.is_file() && kept != permissions {
        files::set_permissions(path.bytes(), kept).map_err(|_| EPERM)?;
    }
    Ok(())
}

fn open_or_named(a: &Arguments, flags_at: usize) -> Result<Path, Errno> {
    const EMPTY_PATH: u64 = 0x1000;
    const NO_FOLLOW: u64 = 0x100;
    if a.flag(flags_at, EMPTY_PATH) && a.text(1)?.is_empty() {
        return path_of(a.int(0)).ok_or(EBADF);
    }
    if a.word(flags_at) & !(EMPTY_PATH | NO_FOLLOW) != 0 {
        return Err(EINVAL);
    }
    let path = a.path_at(0, 1)?;
    Ok(if a.flag(flags_at, NO_FOLLOW) { to_link_itself(&path) } else { behind_descriptor(path) })
}

fn change_permissions(process: Process, path: &Path, permissions: u64) -> Result<(), Errno> {
    check_owner(process, path)?;
    if let Some(index) = terminal_in_path(path.bytes()) {
        terminal::change_owner(index as usize, |owner| owner.permissions = (permissions & PERMISSIONS) as u16);
        return Ok(());
    }
    const AS_GROUP: u64 = 0o2000;
    let (who, status) = (identity::of(process), Status::of_path(path.bytes(), true)?);
    let may_hand_on = who.can(KeepSpecialRights) || who.is_in(status.owners()[1]);
    let permissions = if may_hand_on { permissions } else { permissions & !AS_GROUP };
    files::set_permissions(path.bytes(), (permissions & PERMISSIONS) as u16).map_err(|_| EPERM)
}

/// What the file system gives a new file already is not written again.
pub fn permit_new(process: Process, path: &Path, wanted: u64, usual: u64) {
    _ = own_new(process, path);
    let permissions = wanted & PERMISSIONS & !process.umask();
    if permissions != usual {
        _ = files::set_up_new(path.bytes(), None, Some(permissions as u16));
    }
}

calls! {
    chmod 90 |a| => change_permissions(a.process()?, &behind_descriptor(a.path(0)?), a.word(1))?;
    fchmod 91 |a| => match own::set_permissions(a.int(0), (a.word(1) & PERMISSIONS) as u32) {
        Some(()) => {}
        None => change_permissions(a.process()?, &path_of_open(a)?, a.word(1))?,
    };
    chown 92 |a| => change_owner(a.process()?, &behind_descriptor(a.path(0)?), a.word(1), a.word(2))?;
    fchown 93 |a| => change_owner(a.process()?, &path_of_open(a)?, a.word(1), a.word(2))?;
    lchown 94 |a| => change_owner(a.process()?, &to_link_itself(&a.path(0)?), a.word(1), a.word(2))?;
    umask 95 |a| => a.process()?.change_umask(a.word(0) & 0o777);
    fchownat 260 |a| => change_owner(a.process()?, &open_or_named(a, 4)?, a.word(2), a.word(3))?;
    fchmodat 268 |a| => change_permissions(a.process()?, &behind_descriptor(a.path_at(0, 1)?), a.word(2))?;
    fchmodat2 452 |a| => change_permissions(a.process()?, &open_or_named(a, 3)?, a.word(2))?;
}
