use core::ffi::{c_char, c_int, c_long, c_ulong, c_void};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, AtomicU64, Ordering::Relaxed};

use capi::export;
use capi::memory::{slice, slice_mut, text};
use disk::ext2::{Error, Node, Result, Volume};

use super::{FileSystem, Mount, Source, fill, mount};
use crate::bindings::{ext2_extent_t, fatvol_dirent};
use crate::lock::TaskLock;
use crate::storage::paths;
use crate::timer::clock_chip;

const KEEPS_TARGET: c_int = 1;
const EXCHANGES: c_int = 2;
const FAILED: c_long = -1;
const ALREADY_THERE: c_long = -2;
const NOT_EXT2: c_long = -2;

static DISK_ERRORS: AtomicU64 = AtomicU64::new(0);
static LAST_ERROR: AtomicPtr<c_char> = AtomicPtr::new(null_mut());

fn noted<T>(result: Result<T>) -> Result<T> {
    if let Err(error) = &result {
        LAST_ERROR.store(error.reason().as_ptr().cast_mut(), Relaxed);
        DISK_ERRORS.fetch_add(error.is_of_the_disk().into(), Relaxed);
    }
    result
}

#[derive(Clone, Copy)]
pub struct Files {
    mount: usize,
    volume: &'static Volume<Source>,
}

impl Files {
    pub(super) fn of(mount: &'static Mount) -> Option<Self> {
        let FileSystem::Ext2(volume) = &mount.file_system else { return None };
        Some(Self { mount: mount.index, volume })
    }

    pub fn find(self, path: &[u8]) -> Option<Node> {
        noted(paths::find(self.mount, self.volume, path)).ok()
    }

    pub fn read(self, path: &[u8], offset: u64, out: &mut [u8]) -> Option<usize> {
        let file = self.find(path)?;
        noted(self.volume.read_file(&file, offset, out)).ok()
    }

    pub fn list(self, path: &[u8], out: &mut [fatvol_dirent]) -> Option<usize> {
        let directory = self.find(path)?;
        let mut places = out.iter_mut();
        let mut count = 0;
        let listed = self.volume.list(&directory, |name, node| {
            let Some(place) = places.next() else { return false };
            fill(place, name, node.inode.is_directory(), node.inode.size());
            count += 1;
            true
        });
        noted(listed).ok().map(|()| count)
    }
}

fn files(index: c_int) -> Option<Files> {
    Files::of(mount(index)?)
}

fn look<T>(index: c_int, path: &[u8], run: impl FnOnce(&Volume<Source>, &Node) -> Result<T>) -> Option<T> {
    let files = files(index)?;
    noted(run(files.volume, &files.find(path)?)).ok()
}

fn change<T>(index: c_int, run: impl FnOnce(&Volume<Source>, u32) -> Result<T>) -> Result<T> {
    static TURN: TaskLock<()> = TaskLock::new(());
    let files = files(index).ok_or(Error::Unsupported)?;
    let _turn = TURN.lock();
    noted(run(files.volume, clock_chip::seconds()))
}

fn status(result: Result<()>) -> c_long {
    result.map_or(FAILED, |()| 0)
}

fn len_or_failed(len: Option<usize>) -> c_long {
    len.map_or(FAILED, |len| len as c_long)
}

fn rename(index: c_int, path: &[u8], new_path: &[u8], flags: c_int) -> c_long {
    status(change(index, |volume, now| match flags {
        0 | KEEPS_TARGET => volume.rename(path, new_path, flags == 0, now),
        EXCHANGES => volume.exchange(path, new_path, now),
        _ => Err(Error::Unsupported),
    }))
}

/// # Safety
/// Each of the pointers is null or can be written to.
pub unsafe fn show(node: &Node, size: *mut u32, inode: *mut u32, modified: *mut u32, links: *mut u32, mode: *mut u32) {
    let Node { number, inode: content } = node;
    let (links_there, mode_there) = (content.links().into(), content.mode().into());
    let values = [content.size(), number.get(), content.time_modified(), links_there, mode_there];
    for (to, value) in [size, inode, modified, links, mode].into_iter().zip(values) {
        // SAFETY: passed on to the caller.
        if let Some(to) = unsafe { to.as_mut() } {
            *to = value;
        }
    }
}

export! {
    fn blockdev_mount_errors() -> c_ulong { DISK_ERRORS.load(Relaxed) }
    fn blockdev_mount_last_error() -> *const c_char {
        let last = LAST_ERROR.load(Relaxed);
        if last.is_null() { c"none".as_ptr() } else { last }
    }
    fn blockdev_mount_paths_report() { paths::log_use() }
}

export! {
    unsafe fn blockdev_mount_link_stat(
        index: c_int, path: *const c_char, size: *mut u32, inode: *mut u32, modified: *mut u32, links: *mut u32,
        mode: *mut u32,
    ) -> c_int {
        let Some(link) = files(index).and_then(|files| files.volume.find_link(text(path)).ok()) else { return -1 };
        show(&link, size, inode, modified, links, mode);
        0
    }
    unsafe fn blockdev_mount_readlink(index: c_int, path: *const c_char, out: *mut c_void, room: c_ulong) -> c_long {
        let out = slice_mut(out.cast(), room as usize);
        len_or_failed(files(index).and_then(|files| {
            let link = files.volume.find_link(text(path)).ok()?;
            let target = files.volume.target(&link.inode).ok()?;
            let len = target.len().min(out.len());
            out[..len].copy_from_slice(&target[..len]);
            Some(len)
        }))
    }
    unsafe fn blockdev_mount_seek_data_hole(index: c_int, path: *const c_char, from: c_long, to_hole: c_int) -> c_long {
        if files(index).is_none() {
            return NOT_EXT2;
        }
        let Ok(from) = u64::try_from(from) else { return FAILED };
        let found = look(index, text(path), |volume, file| volume.seek(file, from, to_hole != 0));
        found.flatten().map_or(FAILED, |found| found as c_long)
    }
    unsafe fn blockdev_mount_fiemap(index: c_int, path: *const c_char, out: *mut ext2_extent_t, most: c_int) -> c_int {
        let mut places = core::slice::from_raw_parts_mut(out, most.max(0) as usize).iter_mut();
        let mut count = 0;
        let listed = look(index, text(path), |volume, file| {
            volume.list_runs(file, |run| {
                let Some(place) = places.next() else { return false };
                *place = ext2_extent_t { logical: run.offset_in_file, physical: run.offset_on_disk, length: run.bytes };
                count += 1;
                true
            })
        });
        listed.map_or(-1, |()| count)
    }
    unsafe fn blockdev_mount_getxattr(
        index: c_int, path: *const c_char, name: *const c_char, out: *mut c_void, room: c_ulong,
    ) -> c_long {
        let out = slice_mut(out.cast(), room as usize);
        len_or_failed(look(index, text(path), |volume, node| {
            volume.attribute(node, text(name), |value| {
                out.iter_mut().zip(value).for_each(|(to, byte)| *to = *byte);
                value.len()
            })
        }))
    }
    unsafe fn blockdev_mount_listxattr(index: c_int, path: *const c_char, out: *mut c_char, room: c_ulong) -> c_long {
        let mut places = slice_mut(out.cast(), room as usize).iter_mut();
        let mut len = 0;
        let listed = look(index, text(path), |volume, node| {
            volume.list_attributes(node, |part| {
                places.by_ref().zip(part).for_each(|(to, byte)| *to = *byte);
                len += part.len();
            })
        });
        len_or_failed(listed.map(|()| len))
    }
}

export! {
    unsafe fn blockdev_mount_write(index: c_int, path: *const c_char, data: *const c_void, len: c_ulong) -> c_long {
        let data = slice(data.cast(), len as usize);
        change(index, |volume, now| volume.write_file(text(path), data, now)).map_or(FAILED, |()| len as c_long)
    }
    unsafe fn blockdev_mount_pwrite(
        index: c_int, path: *const c_char, data: *const c_void, len: c_ulong, offset: u64,
    ) -> c_long {
        let data = slice(data.cast(), len as usize);
        change(index, |volume, now| volume.write_at(text(path), offset, data, now)).map_or(FAILED, |()| len as c_long)
    }
    unsafe fn blockdev_mount_remove(index: c_int, path: *const c_char) -> c_long {
        status(change(index, |volume, now| volume.remove(text(path), now)))
    }
    unsafe fn blockdev_mount_mkdir(index: c_int, path: *const c_char) -> c_long {
        match change(index, |volume, now| volume.make_directory(text(path), now)) {
            Err(Error::Exists) => ALREADY_THERE,
            result => status(result),
        }
    }
    unsafe fn blockdev_mount_symlink(index: c_int, path: *const c_char, target: *const c_char) -> c_long {
        status(change(index, |volume, now| volume.make_symlink(text(path), text(target), now)))
    }
    unsafe fn blockdev_mount_link(index: c_int, from: *const c_char, to: *const c_char) -> c_long {
        status(change(index, |volume, now| volume.link(text(from), text(to), now)))
    }
    unsafe fn blockdev_mount_rename(index: c_int, from: *const c_char, to: *const c_char) -> c_long {
        rename(index, text(from), text(to), 0)
    }
    unsafe fn blockdev_mount_rename2(index: c_int, from: *const c_char, to: *const c_char, flags: c_int) -> c_long {
        rename(index, text(from), text(to), flags)
    }
    unsafe fn blockdev_mount_truncate(index: c_int, path: *const c_char, len: u64) -> c_long {
        status(change(index, |volume, now| volume.resize(text(path), len, now)))
    }
    unsafe fn blockdev_mount_utimes(index: c_int, path: *const c_char, read: c_long, modified: c_long) -> c_long {
        status(change(index, |volume, now| {
            volume.change_inode(text(path), now, |inode| {
                if read >= 0 {
                    inode.set_time_read(read as u32);
                }
                if modified >= 0 {
                    inode.set_time_modified(modified as u32);
                }
            })
        }))
    }
    unsafe fn blockdev_mount_chmod(index: c_int, path: *const c_char, mode: u32) -> c_long {
        status(change(index, |volume, now| {
            volume.change_inode(text(path), now, |inode| inode.set_permissions(mode as u16))
        }))
    }
    unsafe fn blockdev_mount_chown(index: c_int, path: *const c_char, user: c_long, group: c_long) -> c_long {
        status(change(index, |volume, now| {
            volume.change_inode(text(path), now, |inode| {
                if user >= 0 {
                    inode.set_user(user as u16);
                }
                if group >= 0 {
                    inode.set_group(group as u16);
                }
            })
        }))
    }
    unsafe fn blockdev_mount_punch(index: c_int, path: *const c_char, offset: u64, len: u64) -> c_long {
        change(index, |volume, _| volume.punch(text(path), offset, len)).map_or(FAILED, c_long::from)
    }
    unsafe fn blockdev_mount_setxattr(
        index: c_int, path: *const c_char, name: *const c_char, value: *const c_void, len: c_ulong,
    ) -> c_long {
        let value = slice(value.cast(), len as usize);
        let result = change(index, |volume, _| volume.set_attribute(text(path), text(name), value));
        result.map_or(FAILED, |()| len as c_long)
    }
    unsafe fn blockdev_mount_removexattr(index: c_int, path: *const c_char, name: *const c_char) -> c_long {
        status(change(index, |volume, _| volume.remove_attribute(text(path), text(name))))
    }
}
