use super::errors::*;
use super::permissions::check_can;
use super::status::Status;
use super::{Arguments, calls, paths};
use crate::files::{Path, binds};
use crate::processes::capabilities::Capability::Administer;
use crate::storage::{self, blocks, mount as volumes};

const READ_ONLY: u64 = 1;
const CHANGES_FLAGS: u64 = 32;
const SHOWS_DIRECTORY: u64 = 4096;
const MOVES: u64 = 8192;
/// How a mount is shared with other namespaces. Here each has a copy of its own, which is what `private` means.
const PRIVATE: u64 = 1 << 18;
const OTHER_WAYS_TO_SHARE: u64 = 1 << 17 | 1 << 19 | 1 << 20;

const KINDS: [(&[u8], &str); 5] =
    [(b"vfat", "fat"), (b"msdos", "fat"), (b"ext2", "ext2"), (b"iso9660", "iso9660"), (b"auto", "")];

fn existing(a: &Arguments, at: usize) -> Result<Path, Errno> {
    let path = paths::without_links(a.path(at)?)?;
    Status::of_path(path.bytes(), true)?;
    Ok(path)
}

fn volume_on(a: &Arguments, target: &Path) -> Result<(Path, &'static str), Errno> {
    if !Status::of_path(target.bytes(), true)?.is_directory() {
        return Err(ENOTDIR);
    }
    let source = a.path(0)?;
    let region = source.bytes().strip_prefix(b"/dev/").and_then(blocks::find).ok_or(ENOTBLK)?;
    storage::find_new();
    let index = region.volume().ok_or(EINVAL)?;
    let kind = volumes::nth(index).ok_or(EINVAL)?.kind();
    if a.has(2) {
        let name = a.text(2)?;
        let (_, wanted) = KINDS.iter().find(|(known, _)| *known == name).ok_or(ENODEV)?;
        if !wanted.is_empty() && *wanted != kind {
            return Err(EINVAL);
        }
    }
    Ok((Path::new(&[alloc::format!("/disk{}", index + 1).as_bytes()]).map_err(|_| ENAMETOOLONG)?, kind))
}

fn mount(a: &Arguments) -> Result<(), Errno> {
    check_can(a.process()?, Administer)?;
    let flags = a.word(3);
    let target = existing(a, 1)?;
    if flags & (PRIVATE | OTHER_WAYS_TO_SHARE) != 0 {
        return if flags & OTHER_WAYS_TO_SHARE == 0 { Ok(()) } else { Err(EINVAL) };
    }
    if flags & MOVES != 0 {
        return Err(EINVAL);
    }
    let is_read_only = flags & READ_ONLY != 0;
    if flags & CHANGES_FLAGS != 0 {
        return binds::set_read_only(target.bytes(), is_read_only).map_err(|_| EINVAL);
    }
    let source = a.text(0)?;
    let (from, kind) = if flags & SHOWS_DIRECTORY != 0 {
        let from = existing(a, 0)?;
        let is_directory = |path: &Path| Status::of_path(path.bytes(), true).is_ok_and(|status| status.is_directory());
        if is_directory(&from) != is_directory(&target) {
            return Err(ENOTDIR);
        }
        (binds::resolve(from.bytes()).map_err(|_| ENAMETOOLONG)?, "none")
    } else {
        volume_on(a, &target)?
    };
    let shown = Path::new(&[&source]).map_err(|_| ENAMETOOLONG)?;
    binds::mount(binds::Mounted { from, to: target, source: shown, kind, is_read_only }).map_err(|_| ENOMEM)
}

fn unmount(a: &Arguments) -> Result<(), Errno> {
    check_can(a.process()?, Administer)?;
    let target = existing(a, 0)?;
    storage::flush_all().then_some(()).ok_or(EIO)?;
    binds::unmount(target.bytes()).map_err(|_| EINVAL)
}

pub fn describe_disk(a: &Arguments, name: &[u8]) -> Result<(), Errno> {
    const SECTOR: i32 = 512;
    const IS_READ_ONLY: u64 = 0x125E;
    const SECTORS: u64 = 0x1260;
    const FORGET_CACHED: u64 = 0x1261;
    const SECTOR_SIZE: u64 = 0x1268;
    const REAL_SECTOR_SIZE: u64 = 0x127B;
    const BLOCK_SIZE: u64 = 0x8008_1270;
    const BYTES: u64 = 0x8008_1272;
    let region = blocks::find(name).ok_or(ENXIO)?;
    match a.request() {
        BYTES => a.write(2, region.bytes()),
        SECTORS => a.write(2, region.sectors),
        SECTOR_SIZE | REAL_SECTOR_SIZE => a.write(2, SECTOR),
        BLOCK_SIZE => a.write(2, 4096i32),
        IS_READ_ONLY => a.write(2, 1i32),
        FORGET_CACHED => storage::flush_all().then_some(()).ok_or(EIO),
        _ => Err(ENOTTY),
    }
}

fn unshare(a: &Arguments) -> Result<(), Errno> {
    const MOUNTS: u64 = 0x2_0000;
    const DIRECTORY: u64 = 0x200;
    const DESCRIPTORS: u64 = 0x400;
    let (process, flags) = (a.process()?, a.word(0));
    if flags & !(MOUNTS | DIRECTORY | DESCRIPTORS) != 0 || flags & !MOUNTS != 0 && process.has_more_threads() {
        return Err(EINVAL);
    }
    if flags & MOUNTS != 0 {
        check_can(process, Administer)?;
        binds::unshare().map_err(|_| ENOSPC)?;
    }
    Ok(())
}

calls! {
    unshare 272 |a| => unshare(a)?;
    mount 165 |a| => mount(a)?;
    umount2 166 |a| => unmount(a)?;
}
