use super::errors::*;
use super::paths;
use super::status::Status;
use crate::files::binds::{self, Rules};
use crate::files::open_path::to_link_itself;
use crate::files::{self, Path};
use crate::processes::Process;
use crate::processes::capabilities::Capability::{self, ActAsOwner, IgnorePermissions};
use crate::processes::identity::{self, Identity, RUN, WRITE};

fn parent_of(path: &[u8]) -> Option<&[u8]> {
    path.iter().rposition(|&byte| byte == b'/').filter(|&slash| slash > 0).map(|slash| &path[..slash])
}

fn is_ours(path: &[u8]) -> bool {
    paths::is_made_by_the_kernel(path) && !files::is_in_memory(path)
}

pub fn check(who: &Identity, status: &Status, wanted: u32) -> Result<(), Errno> {
    if status.allows(who, wanted) { Ok(()) } else { Err(EACCES) }
}

pub fn check_path(process: Process, path: &Path, wanted: u32) -> Result<(), Errno> {
    if wanted & WRITE != 0 {
        check_can_change(path)?;
    }
    let who = identity::of(process);
    if who.can(IgnorePermissions) {
        return Ok(());
    }
    let status = Status::of_path(path.bytes(), true)?;
    if !is_ours(path.bytes()) {
        check_way(process, &paths::without_links(path.clone())?)?;
    }
    check(&who, &status, wanted)
}

pub fn check_way(process: Process, path: &Path) -> Result<(), Errno> {
    let who = identity::of(process);
    if who.can(IgnorePermissions) || is_ours(path.bytes()) {
        return Ok(());
    }
    let Some(parent) = parent_of(path.bytes()) else { return Ok(()) };
    let may_pass = |directory: &[u8]| match Status::of_path(directory, false) {
        Ok(status) if status.is_directory() => check(&who, &status, RUN),
        _ => Ok(()),
    };
    match paths::resolve(Path::new(&[parent]).map_err(|_| ENAMETOOLONG)?, true, &may_pass) {
        Ok(parent) => may_pass(parent.bytes()),
        Err(EACCES) => Err(EACCES),
        Err(_) => Ok(()),
    }
}

pub fn rules_of(path: &Path) -> Result<Rules, Errno> {
    if !binds::have_rules() {
        return Ok(Rules::default());
    }
    Ok(binds::rules_of(&paths::without_links(path.clone())?))
}

fn check_can_change(path: &Path) -> Result<(), Errno> {
    if rules_of(path)?.is_read_only { Err(EROFS) } else { Ok(()) }
}

pub fn check_new(process: Process, path: &Path) -> Result<(), Errno> {
    let parent = parent_of(path.bytes()).unwrap_or(b"/");
    check_can_change(&Path::new(&[parent])?)?;
    let who = identity::of(process);
    match parent_of(path.bytes()).filter(|_| !who.can(IgnorePermissions)) {
        Some(parent) => match Status::of_path(parent, true) {
            Ok(status) => check(&who, &status, WRITE | RUN),
            Err(_) => Ok(()),
        },
        None => Ok(()),
    }
}

pub fn check_removal(process: Process, path: &Path) -> Result<(), Errno> {
    check_new(process, path)?;
    let who = identity::of(process);
    let Some(parent) = parent_of(path.bytes()).filter(|_| !who.can(ActAsOwner)) else { return Ok(()) };
    let parent = Status::of_path(parent, true)?;
    let owns = |status: &Status| status.owners()[0] == who.user.effective;
    if parent.keeps_files() && !owns(&parent) && !owns(&Status::of_path(path.bytes(), false)?) {
        return Err(EPERM);
    }
    Ok(())
}

pub fn check_owner(process: Process, path: &Path) -> Result<(), Errno> {
    check_can_change(path)?;
    let who = identity::of(process);
    if who.can(ActAsOwner) || Status::of_path(path.bytes(), true)?.owners()[0] == who.user.effective {
        Ok(())
    } else {
        Err(EPERM)
    }
}

pub fn check_can(process: Process, capability: Capability) -> Result<(), Errno> {
    if identity::can(process, capability) { Ok(()) } else { Err(EPERM) }
}

pub fn group_handed_on_to(path: &Path) -> Option<u32> {
    parent_of(path.bytes()).and_then(|parent| Status::of_path(parent, true).ok()?.group_for_new())
}

pub fn own_new(process: Process, path: &Path) -> Result<(), Errno> {
    let who = identity::of(process);
    let (user, group) = (who.user.effective, group_handed_on_to(path).unwrap_or(who.group.effective));
    if [user, group] == [identity::ROOT; 2] || is_ours(path.bytes()) {
        return Ok(());
    }
    files::set_up_new(to_link_itself(path).bytes(), Some([user, group]), None).map_err(|_| EPERM)
}
