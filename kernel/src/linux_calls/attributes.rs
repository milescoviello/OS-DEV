use alloc::vec::Vec;

use super::errors::*;
use super::paths::behind_descriptor;
use super::permissions::check_path;
use super::status::Status;
use super::{Arguments, calls};
use crate::descriptors::programs::path_of;
use crate::files::open_path::to_link_itself;
use crate::files::{self, Path};
use crate::processes::identity::{READ, WRITE};

const LARGEST_VALUE: usize = 64 * 1024;

fn followed(a: &Arguments) -> Result<Path, Errno> {
    Ok(behind_descriptor(a.path(0)?))
}

fn itself(a: &Arguments) -> Result<Path, Errno> {
    Ok(to_link_itself(&a.path(0)?))
}

fn opened(a: &Arguments) -> Result<Path, Errno> {
    path_of(a.int(0)).ok_or(EBADF)
}

fn name(a: &Arguments) -> Result<Vec<u8>, Errno> {
    const LONGEST: usize = 255;
    let name = a.text(1)?;
    if !(1..=LONGEST).contains(&name.len()) {
        return Err(ERANGE);
    }
    if name.starts_with(b"user.") { Ok(name) } else { Err(EOPNOTSUPP) }
}

fn reason(error: files::Error) -> Errno {
    match error {
        files::Error::Failed => ENODATA,
        files::Error::Unsupported => EOPNOTSUPP,
        error => error.into(),
    }
}

/// Linux keeps these only for what has a content of its own.
fn can_have_some(path: &Path) -> Result<bool, Errno> {
    let status = Status::of_path(path.bytes(), true)?;
    Ok(status.is_regular() || status.is_directory())
}

fn show(a: &Arguments, at: usize, read: impl Fn(&mut [u8]) -> files::Result<usize>) -> Result<usize, Errno> {
    let room = a.len(at + 1).min(LARGEST_VALUE);
    if room == 0 {
        return read(&mut []).map_err(reason);
    }
    let mut out = a.output(at, room)?;
    let len = read(&mut out).map_err(reason)?;
    if len > room {
        return Err(ERANGE);
    }
    out.give(len).ok_or(EFAULT)?;
    Ok(len)
}

fn get(a: &Arguments, path: &Path) -> Result<usize, Errno> {
    let name = name(a)?;
    if !can_have_some(path)? {
        return Err(ENODATA);
    }
    check_path(a.process()?, path, READ)?;
    show(a, 2, |out| files::attribute(path.bytes(), &name, out))
}

fn list(a: &Arguments, path: &Path) -> Result<usize, Errno> {
    if can_have_some(path)? { show(a, 1, |out| files::list_attributes(path.bytes(), out)) } else { Ok(0) }
}

fn set(a: &Arguments, path: &Path) -> Result<(), Errno> {
    const ONLY_NEW: u64 = 1;
    const ONLY_KNOWN: u64 = 2;
    let (name, len, how) = (name(a)?, a.len(3), a.word(4));
    if how > ONLY_KNOWN {
        return Err(EINVAL);
    }
    if len > LARGEST_VALUE {
        return Err(E2BIG);
    }
    can_have_some(path)?.then_some(()).ok_or(EPERM)?;
    check_path(a.process()?, path, WRITE)?;
    let is_known = match files::attribute(path.bytes(), &name, &mut []) {
        Ok(_) => true,
        Err(files::Error::Failed) => false,
        Err(error) => return Err(reason(error)),
    };
    match how {
        ONLY_NEW if is_known => Err(EEXIST),
        ONLY_KNOWN if !is_known => Err(ENODATA),
        _ => files::set_attribute(path.bytes(), &name, &a.input(2, len)?).map(|_| ()).map_err(reason),
    }
}

fn remove(a: &Arguments, path: &Path) -> Result<(), Errno> {
    let name = name(a)?;
    can_have_some(path)?.then_some(()).ok_or(EPERM)?;
    check_path(a.process()?, path, WRITE)?;
    files::remove_attribute(path.bytes(), &name).map_err(reason)
}

calls! {
    setxattr 188 |a| => set(a, &followed(a)?)?;
    lsetxattr 189 |a| => set(a, &itself(a)?)?;
    fsetxattr 190 |a| => set(a, &opened(a)?)?;
    getxattr 191 |a| => get(a, &followed(a)?)?;
    lgetxattr 192 |a| => get(a, &itself(a)?)?;
    fgetxattr 193 |a| => get(a, &opened(a)?)?;
    listxattr 194 |a| => list(a, &followed(a)?)?;
    llistxattr 195 |a| => list(a, &itself(a)?)?;
    flistxattr 196 |a| => list(a, &opened(a)?)?;
    removexattr 197 |a| => remove(a, &followed(a)?)?;
    lremovexattr 198 |a| => remove(a, &itself(a)?)?;
    fremovexattr 199 |a| => remove(a, &opened(a)?)?;
}
