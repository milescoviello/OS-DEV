use core::ffi::CStr;

use disk::SECTOR;

use super::{mount, set_sectors};
use crate::files::open_path::OpenPath;
use crate::files::{self, Path, shared_pages};
use crate::lock::{Lock, TaskLock};

pub const MOST: usize = 8;
pub const LONGEST_NAME: usize = 64;
pub const NAMES: [&CStr; MOST] = [c"loop0", c"loop1", c"loop2", c"loop3", c"loop4", c"loop5", c"loop6", c"loop7"];

#[derive(Clone, Copy)]
pub struct Setup {
    pub offset: u64,
    pub limit: u64,
    pub is_read_only: bool,
    pub ends_with_mount: bool,
    pub shows_parts: bool,
    pub name: [u8; LONGEST_NAME],
}

struct Attached {
    file: OpenPath,
    mount: usize,
    setup: Setup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Taken,
    NotAttached,
    NotPossible,
}

static ALL: [Lock<Option<Attached>>; MOST] = [const { Lock::new(None) }; MOST];
static CHANGING: TaskLock<()> = TaskLock::new(());

pub fn number(name: &[u8]) -> Option<usize> {
    NAMES.iter().position(|known| known.to_bytes() == name)
}

pub fn first_free() -> Option<usize> {
    ALL.iter().position(|place| place.lock().is_none())
}

pub fn setup(number: usize) -> Option<Setup> {
    ALL.get(number)?.lock().as_ref().map(|attached| attached.setup)
}

pub fn file_name(number: usize) -> Option<Path> {
    ALL.get(number)?.lock().as_ref().map(|attached| attached.file.name())
}

fn place(number: usize) -> Option<(Path, u64)> {
    ALL.get(number)?.lock().as_ref().map(|attached| (Path::clone(&attached.file), attached.setup.offset))
}

const fn sectors_of(size: u64, offset: u64, limit: u64) -> u64 {
    let rest = size.saturating_sub(offset);
    let bytes = if limit != 0 && limit < rest { limit } else { rest };
    bytes / SECTOR as u64
}

pub fn sectors(number: usize) -> Option<u64> {
    let (path, offset) = place(number)?;
    let (status, _) = files::status(&path, true).ok()?;
    Some(sectors_of(status.size, offset, setup(number)?.limit))
}

pub fn attach(number: usize, file: OpenPath, setup: Setup) -> Result<(), Refusal> {
    let _turn = CHANGING.lock();
    let place = ALL.get(number).ok_or(Refusal::NotAttached)?;
    if place.lock().is_some() {
        return Err(Refusal::Taken);
    }
    // Each step of such a tower needs its own part of the kernel's stack.
    let mount = file.place().map(|place| place.mount).filter(|&mount| !mount::is_on_loop(mount));
    let mount = mount.ok_or(Refusal::NotPossible)?;
    *place.lock() = Some(Attached { file, mount, setup });
    look_again(number);
    Ok(())
}

pub fn replace(number: usize, file: OpenPath) -> Result<(), Refusal> {
    let _turn = CHANGING.lock();
    let mount = file.place().ok_or(Refusal::NotPossible)?.mount;
    let size = |path: &Path| files::status(path, true).ok().map(|(status, _)| status.size);
    let before = place(number).ok_or(Refusal::NotAttached)?.0;
    if can_write(number) || mount::is_on_loop(mount) || size(&before) != size(&file) {
        return Err(Refusal::NotPossible);
    }
    let setup = setup(number).ok_or(Refusal::NotAttached)?;
    let old = ALL[number].lock().replace(Attached { file, mount, setup });
    drop(old);
    Ok(())
}

pub fn change(number: usize, change: impl FnOnce(&mut Setup)) -> Result<(), Refusal> {
    let _turn = CHANGING.lock();
    let place = ALL.get(number).ok_or(Refusal::NotAttached)?;
    change(&mut place.lock().as_mut().ok_or(Refusal::NotAttached)?.setup);
    Ok(())
}

pub fn look_again(number: usize) {
    set_sectors(super::Driver::Loop(number), sectors(number).unwrap_or(0));
}

pub fn detach(number: usize) -> Result<(), Refusal> {
    let _turn = CHANGING.lock();
    let attached = ALL.get(number).ok_or(Refusal::NotAttached)?.lock().take().ok_or(Refusal::NotAttached)?;
    look_again(number);
    drop(attached);
    Ok(())
}

pub fn can_write(number: usize) -> bool {
    setup(number).is_some_and(|setup| !setup.is_read_only)
}

pub fn read(number: usize, first: u64, out: &mut [u8]) -> Option<()> {
    let (path, offset) = place(number)?;
    let len = shared_pages::read_at(&path, offset.checked_add(first.checked_mul(SECTOR as u64)?)?, out).ok()?;
    out[len..].fill(0);
    Some(())
}

pub fn write(number: usize, first: u64, data: &[u8]) -> Option<()> {
    let (path, offset) = place(number).filter(|_| can_write(number))?;
    let at = offset.checked_add(first.checked_mul(SECTOR as u64)?)?;
    (shared_pages::write_at(&path, at, data).ok()? == data.len()).then_some(())
}

pub fn flush(number: usize) -> Option<()> {
    let mount = ALL.get(number)?.lock().as_ref().map(|attached| attached.mount);
    mount.map_or(Some(()), |mount| mount::nth(mount)?.flush())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_a_file_has_only_whole_sectors() {
        assert_eq!(sectors_of(10_000, 0, 0), 19);
        assert_eq!(sectors_of(10_000, 4096, 0), 11);
        assert_eq!(sectors_of(10_000, 4096, 1024), 2);
        assert_eq!(sectors_of(10_000, 4096, 1 << 40), 11);
        assert_eq!(sectors_of(10_000, 20_000, 0), 0);
    }
}
