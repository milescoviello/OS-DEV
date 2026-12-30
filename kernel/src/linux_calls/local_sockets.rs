use alloc::format;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::c_int;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use super::errors::*;
use super::permissions::{check_new, check_path, own_new};
use super::status::Status;
use super::{Arguments, paths};
use crate::descriptors::{Refusal, socket_programs as own};
use crate::files::open_path::to_link_itself;
use crate::files::{self, Path};
use crate::ipc::mailbox::Name;
use crate::ipc::socket;
use crate::processes::Process;
use crate::processes::identity::WRITE;
use crate::user;

const FAMILY: [u8; 2] = 1u16.to_le_bytes();
const LONGEST: usize = 108;

pub struct LocalName {
    pub bytes: Name,
    path: Option<Path>,
}

fn shared(bytes: &[u8]) -> Result<Name, Errno> {
    let mut own = Vec::new();
    own.try_reserve_exact(bytes.len()).map_err(|_| ENOMEM)?;
    own.extend_from_slice(bytes);
    Ok(Arc::new(own))
}

pub fn read_name(process: Process, address: u64, len: usize) -> Result<LocalName, Errno> {
    let mut bytes = [0; FAMILY.len() + LONGEST];
    let bytes = bytes.get_mut(..len).filter(|bytes| bytes.len() > FAMILY.len()).ok_or(EINVAL)?;
    user::read(address, bytes).then_some(()).ok_or(EFAULT)?;
    let (family, name) = bytes.split_at(FAMILY.len());
    if family != FAMILY {
        return Err(EAFNOSUPPORT);
    }
    if name[0] == 0 {
        return Ok(LocalName { bytes: shared(name)?, path: None });
    }
    let path = paths::translate(process, name.split(|&byte| byte == 0).next().unwrap_or_default())?;
    Ok(LocalName { bytes: shared(path.bytes())?, path: Some(path) })
}

impl LocalName {
    pub fn check_reachable(&self, process: Process) -> Result<(), Errno> {
        let Some(path) = &self.path else { return Ok(()) };
        match Status::of_path(path.bytes(), true) {
            Ok(_) => check_path(process, path, WRITE),
            // The kernel's own servers have no file.
            Err(_) if socket::is_listened_on(path.bytes()) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

pub fn write_name(address: u64, room: usize, name: Option<&Name>) -> Result<c_int, Errno> {
    let mut whole = Vec::new();
    whole.try_reserve_exact(FAMILY.len() + Path::MOST).map_err(|_| ENOMEM)?;
    whole.extend_from_slice(&FAMILY);
    match name.map(|name| &name[..]) {
        Some(name) if name.starts_with(&[0]) => whole.extend_from_slice(name),
        Some(path) => {
            whole.extend_from_slice(paths::as_seen(path));
            whole.push(0);
        }
        None => {}
    }
    user::write(address, &whole[..whole.len().min(room)]).then_some(()).ok_or(EFAULT)?;
    Ok(whole.len() as c_int)
}

pub fn write_name_if_wanted(a: &Arguments, at: usize, name: Option<&Name>) -> Result<(), Errno> {
    if !a.has(at) {
        return Ok(());
    }
    let room = usize::try_from(a.read::<c_int>(at + 1)?).map_err(|_| EINVAL)?;
    a.write(at + 1, write_name(a.word(at), room, name)?)
}

/// Linux chooses the name when a program gives none but the family.
fn bind_to_any_name(number: c_int) -> Result<(), Errno> {
    const NAMES: u32 = 1 << 20;
    static NEXT: AtomicU32 = AtomicU32::new(0);
    for _ in 0..NAMES {
        let name = format!("\0{:05x}", NEXT.fetch_add(1, Relaxed) % NAMES);
        match own::bind_local(number, &shared(name.as_bytes())?) {
            Err(Refusal::IsTaken) => {}
            result => return Ok(result?),
        }
    }
    Err(ENOSPC)
}

pub fn bind(a: &Arguments) -> Result<(), Errno> {
    let process = a.process()?;
    if own::own_name(a.int(0)).is_some() {
        return Err(EINVAL);
    }
    if a.len(2) == FAMILY.len() {
        return bind_to_any_name(a.int(0));
    }
    let name = read_name(process, a.word(1), a.len(2))?;
    if let Some(path) = &name.path {
        check_new(process, path)?;
        files::make_socket(path.bytes()).map_err(|error| match error {
            files::Error::Exists => EADDRINUSE,
            error => error.into(),
        })?;
        own_new(process, path)?;
        let permissions = own::permissions(a.int(0)).ok_or(EBADF)? & !(process.umask() as u32);
        files::set_up_new(to_link_itself(path).bytes(), None, Some(permissions as u16))?;
    }
    Ok(own::bind_local(a.int(0), &name.bytes)?)
}

pub fn connect(a: &Arguments) -> Result<(), Errno> {
    let process = a.process()?;
    let name = read_name(process, a.word(1), a.len(2))?;
    name.check_reachable(process)?;
    Ok(own::connect_local(a.int(0), &name.bytes)?)
}
