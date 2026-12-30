use core::ffi::c_int;

use super::errors::*;
use super::status::Status;
use super::{Arguments, paths};
use crate::descriptors::programs::{self as open_files, Sort, sort};
use crate::files::open_path::OpenPath;
use crate::files::volumes::device_number;
use crate::native_calls::Plain;
use crate::storage::loops::{self, LONGEST_NAME, Refusal, Setup};
use crate::storage::{self, blocks};

const READ_ONLY: u32 = 1;
const ENDS_WITH_MOUNT: u32 = 4;
const SHOWS_PARTS: u32 = 8;
const SECTOR: u32 = 512;

#[repr(C)]
#[derive(Clone, Copy)]
struct Info {
    disk: u64,
    inode: u64,
    device: u64,
    offset: u64,
    limit: u64,
    number: u32,
    cipher: u32,
    key_len: u32,
    flags: u32,
    name: [u8; LONGEST_NAME],
    cipher_name: [u8; LONGEST_NAME],
    key: [u8; 32],
    own: [u64; 2],
}

/// The one from before images could be larger than 2 GiB. Test programs still use it.
#[repr(C)]
#[derive(Clone, Copy)]
struct OldInfo {
    number: u32,
    unused: u32,
    disk: u64,
    inode: u64,
    device: u64,
    offset: i32,
    cipher: u32,
    key_len: u32,
    flags: u32,
    name: [u8; LONGEST_NAME],
    key: [u8; 32],
    own: [u64; 2],
    unused_at_the_end: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Wanted {
    file: u32,
    block_size: u32,
    info: Info,
    unused: [u64; 8],
}

// SAFETY: only numbers, without space between them.
unsafe impl Plain for Info {}
// SAFETY: as above.
unsafe impl Plain for OldInfo {}
// SAFETY: as above.
unsafe impl Plain for Wanted {}

impl TryFrom<OldInfo> for Info {
    type Error = Errno;

    fn try_from(old: OldInfo) -> Result<Self, Errno> {
        let OldInfo { number, disk, inode, device, cipher, key_len, flags, name, key, own, .. } = old;
        let offset = u64::try_from(old.offset).map_err(|_| EINVAL)?;
        let cipher_name = [0; LONGEST_NAME];
        Ok(Self { disk, inode, device, offset, limit: 0, number, cipher, key_len, flags, name, cipher_name, key, own })
    }
}

impl TryFrom<Info> for OldInfo {
    type Error = Errno;

    fn try_from(info: Info) -> Result<Self, Errno> {
        let Info { disk, inode, device, number, cipher, key_len, flags, name, key, own, .. } = info;
        let offset = i32::try_from(info.offset).map_err(|_| EOVERFLOW)?;
        let (unused, unused_at_the_end) = (0, [0; 2]);
        Ok(Self {
            number,
            unused,
            disk,
            inode,
            device,
            offset,
            cipher,
            key_len,
            flags,
            name,
            key,
            own,
            unused_at_the_end,
        })
    }
}

impl From<Refusal> for Errno {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Taken => EBUSY,
            Refusal::NotAttached => ENXIO,
            Refusal::NotPossible => EINVAL,
        }
    }
}

impl Info {
    fn setup(&self, is_read_only: bool) -> Result<Setup, Errno> {
        if self.cipher != 0 || self.offset.checked_add(self.limit).is_none_or(|end| end > i64::MAX as u64) {
            return Err(EINVAL);
        }
        Ok(Setup {
            offset: self.offset,
            limit: self.limit,
            is_read_only,
            ends_with_mount: self.flags & ENDS_WITH_MOUNT != 0,
            shows_parts: self.flags & SHOWS_PARTS != 0,
            name: self.name,
        })
    }
}

const PLAIN: Setup = Setup {
    offset: 0,
    limit: 0,
    is_read_only: false,
    ends_with_mount: false,
    shows_parts: false,
    name: [0; LONGEST_NAME],
};

fn opened(file: c_int) -> Result<OpenPath, Errno> {
    if !matches!(sort(file).ok_or(EBADF)?, Sort::File) || !Status::of_open(file)?.is_regular() {
        return Err(EINVAL);
    }
    OpenPath::new(&open_files::path_of(file).ok_or(EBADF)?).ok_or(ENOMEM)
}

fn attach(number: usize, file: c_int, setup: Setup) -> Result<(), Errno> {
    let path = opened(file)?;
    let is_read_only = setup.is_read_only || !open_files::access(file).ok_or(EBADF)?.may_write;
    loops::attach(number, path, Setup { is_read_only, ..setup })?;
    storage::find_new();
    Ok(())
}

fn configure(a: &Arguments, number: usize) -> Result<(), Errno> {
    let wanted = a.read::<Wanted>(2)?;
    if !matches!(wanted.block_size, 0 | SECTOR) {
        return Err(EINVAL);
    }
    attach(number, wanted.file.cast_signed(), wanted.info.setup(wanted.info.flags & READ_ONLY != 0)?)
}

fn info(number: usize) -> Result<Info, Errno> {
    let setup = loops::setup(number).ok_or(ENXIO)?;
    let file = loops::file_name(number).ok_or(ENXIO)?;
    let status = Status::of_path(&file, true)?;
    let flags =
        [(setup.is_read_only, READ_ONLY), (setup.ends_with_mount, ENDS_WITH_MOUNT), (setup.shows_parts, SHOWS_PARTS)];
    let mut name = setup.name;
    if name[0] == 0 {
        let seen = paths::as_seen(&file);
        let len = seen.len().min(LONGEST_NAME - 1);
        name[..len].copy_from_slice(&seen[..len]);
    }
    Ok(Info {
        disk: device_number(status.disk()),
        inode: status.inode(),
        device: 0,
        offset: setup.offset,
        limit: setup.limit,
        number: number as u32,
        cipher: 0,
        key_len: 0,
        flags: flags.into_iter().filter(|(is_set, _)| *is_set).fold(0, |all, (_, flag)| all | flag),
        name,
        cipher_name: [0; LONGEST_NAME],
        key: [0; 32],
        own: [0; 2],
    })
}

fn set_info(number: usize, info: &Info) -> Result<(), Errno> {
    let before = loops::setup(number).ok_or(ENXIO)?;
    let new = info.setup(before.is_read_only)?;
    let new = Setup { shows_parts: new.shows_parts || before.shows_parts, ..new };
    let is_elsewhere = (new.offset, new.limit) != (before.offset, before.limit);
    if is_elsewhere && is_mounted(number) {
        return Err(EBUSY);
    }
    loops::change(number, |setup| *setup = new)?;
    if is_elsewhere {
        loops::look_again(number);
    }
    Ok(())
}

fn is_mounted(number: usize) -> bool {
    blocks::find(loops::NAMES[number].to_bytes()).is_some_and(|region| region.is_in_use())
}

pub fn control(a: &Arguments, number: usize) -> Option<Result<(), Errno>> {
    const ATTACH: u64 = 0x4C00;
    const DETACH: u64 = 0x4C01;
    const SET_OLD_INFO: u64 = 0x4C02;
    const GET_OLD_INFO: u64 = 0x4C03;
    const SET_INFO: u64 = 0x4C04;
    const GET_INFO: u64 = 0x4C05;
    const REPLACE: u64 = 0x4C06;
    const LOOK_AGAIN: u64 = 0x4C07;
    const SET_SECTOR: u64 = 0x4C09;
    const CONFIGURE: u64 = 0x4C0A;
    let run = || match a.request() {
        ATTACH => attach(number, a.int(2), PLAIN),
        CONFIGURE => configure(a, number),
        DETACH if is_mounted(number) => Ok(loops::change(number, |setup| setup.ends_with_mount = true)?),
        DETACH => Ok(loops::detach(number)?),
        REPLACE => {
            loops::setup(number).ok_or(ENXIO)?;
            Ok(loops::replace(number, opened(a.int(2))?)?)
        }
        SET_INFO => set_info(number, &a.read(2)?),
        SET_OLD_INFO => set_info(number, &a.read::<OldInfo>(2)?.try_into()?),
        GET_INFO => a.write(2, info(number)?),
        GET_OLD_INFO => a.write(2, OldInfo::try_from(info(number)?)?),
        LOOK_AGAIN => {
            loops::setup(number).ok_or(ENXIO)?;
            loops::look_again(number);
            Ok(())
        }
        SET_SECTOR if loops::setup(number).is_none() => Err(ENXIO),
        SET_SECTOR => {
            if a.word(2) == u64::from(SECTOR) {
                Ok(())
            } else {
                Err(EINVAL)
            }
        }
        _ => Err(ENOTTY),
    };
    matches!(a.request(), 0x4C00..0x4D00).then(run)
}

pub fn control_all(a: &Arguments) -> Result<c_int, Errno> {
    const ADD: u64 = 0x4C80;
    const REMOVE: u64 = 0x4C81;
    const FIND_FREE: u64 = 0x4C82;
    let number = || usize::try_from(a.signed(2)).ok().filter(|&number| number < loops::MOST);
    match a.request() {
        FIND_FREE => Ok(loops::first_free().ok_or(ENOSPC)? as c_int),
        ADD if a.signed(2) < 0 || number().is_some() => Err(EEXIST),
        ADD => Err(ENOSPC),
        REMOVE => Err(if number().is_some() { EBUSY } else { ENODEV }),
        _ => Err(ENOTTY),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_structures_are_as_long_as_on_linux() {
        assert_eq!([size_of::<Info>(), size_of::<OldInfo>(), size_of::<Wanted>()], [232, 168, 304]);
    }
}
