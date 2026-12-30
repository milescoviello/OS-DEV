use core::ffi::{c_char, c_int};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, AtomicU64, Ordering::Relaxed};

use disk::ext2::{self, Node, Time, Volume};

use super::Source;
use crate::files::volumes::device_number;
use crate::files::{self, Entry, Path, Run, Status, Times};
use crate::lock::TaskLock;
use crate::timer::clock_chip;

const KEEPS_TARGET: c_int = 1;
const EXCHANGES: c_int = 2;

static DISK_ERRORS: AtomicU64 = AtomicU64::new(0);

pub fn errors() -> u64 {
    DISK_ERRORS.load(Relaxed)
}
static LAST_ERROR: AtomicPtr<c_char> = AtomicPtr::new(null_mut());

impl From<ext2::Error> for files::Error {
    fn from(error: ext2::Error) -> Self {
        if error == ext2::Error::LeadsAway {
            return Self::LeadsAway;
        }
        LAST_ERROR.store(error.reason().as_ptr().cast_mut(), Relaxed);
        DISK_ERRORS.fetch_add(error.is_of_the_disk().into(), Relaxed);
        match error {
            ext2::Error::Exists => Self::Exists,
            ext2::Error::Full => Self::Full,
            ext2::Error::IsDirectory => Self::IsDirectory,
            ext2::Error::NotDirectory => Self::NotDirectory,
            ext2::Error::NotEmpty => Self::NotEmpty,
            ext2::Error::IntoItself => Self::IntoItself,
            _ => Self::Failed,
        }
    }
}

type Result<T> = files::Result<T>;

#[derive(Clone, Copy)]
pub(super) struct Files<'a> {
    pub(super) volume: &'a Volume<Source>,
    pub(super) turn: &'a TaskLock<()>,
}

fn status_of(node: &Node) -> Status {
    let Node { number, inode } = node;
    Status {
        mode: inode.mode().into(),
        links: inode.links().into(),
        size: inode.size(),
        times: Times {
            read: inode.time_read(),
            changed: inode.time_changed(),
            modified: inode.time_modified(),
            made: inode.time_made(),
        },
        inode: number.get(),
        device: inode.major_and_minor().map_or(0, device_number),
        user: inode.user(),
        group: inode.group(),
        sectors: Some(inode.sectors()),
    }
}

impl Files<'_> {
    fn find(self, path: &Path) -> Result<Node> {
        Ok(self.volume.find(path.bytes())?)
    }

    fn change<T>(self, change: impl FnOnce(&Volume<Source>, Time) -> ext2::Result<T>) -> Result<T> {
        self.change_by(0, change)
    }

    fn change_by<T>(self, bytes: usize, change: impl FnOnce(&Volume<Source>, Time) -> ext2::Result<T>) -> Result<T> {
        self.volume.make_room(bytes);
        let _turn = self.turn.lock();
        Ok(change(self.volume, clock_chip::time())?)
    }

    pub fn link(self, path: &Path) -> Result<u32> {
        Ok(self.volume.find_link(path.bytes())?.number.get())
    }

    pub fn delete_unnamed(self, inode: u32) -> Result<()> {
        self.change(|volume, now| volume.delete_unnamed(inode, now))
    }

    pub fn delete_all_unnamed(self) -> Result<usize> {
        self.change(|volume, now| volume.delete_all_unnamed(now))
    }

    pub fn read(self, path: &Path, offset: u64, out: &mut [u8]) -> Result<usize> {
        Ok(self.volume.read_file(&self.find(path)?, offset, out)?)
    }

    pub fn status(self, path: &Path, follows: bool) -> Result<Status> {
        let node = if follows { self.find(path)? } else { self.volume.find_without_following(path.bytes())? };
        Ok(status_of(&node))
    }

    pub fn list(self, path: &Path, show: &mut dyn FnMut(&Entry) -> bool) -> Result<()> {
        let directory = self.find(path)?;
        Ok(self.volume.list(&directory, |name, node| {
            let is_directory = node.inode.is_directory();
            let size = if is_directory { 0 } else { node.inode.size() };
            let kind = (node.inode.mode() >> 12) as u8;
            show(&Entry { inode: node.number.get(), is_directory, kind, ..Entry::new(name, size) })
        })?)
    }

    pub fn write(self, path: &Path, data: &[u8]) -> Result<usize> {
        self.change_by(data.len(), |volume, now| volume.write_file(path.bytes(), data, now)).map(|()| data.len())
    }

    pub fn write_at(self, path: &Path, offset: u64, data: &[u8]) -> Result<usize> {
        self.change_by(data.len(), |volume, now| volume.write_at(path.bytes(), offset, data, now)).map(|()| data.len())
    }

    pub fn remove(self, path: &Path) -> Result<()> {
        self.change(|volume, now| volume.remove(path.bytes(), now))
    }

    pub fn make_directory(self, path: &Path) -> Result<()> {
        self.change(|volume, now| volume.make_directory(path.bytes(), now))
    }

    pub fn make_link(self, path: &Path, target: &[u8]) -> Result<()> {
        self.change(|volume, now| volume.make_symlink(path.bytes(), target, now))
    }

    pub fn make_socket(self, path: &Path) -> Result<()> {
        self.change(|volume, now| volume.make_socket(path.bytes(), now))
    }

    pub fn make_device(self, path: &Path, is_disk: bool, number: [u32; 2]) -> Result<()> {
        self.change(|volume, now| volume.make_device(path.bytes(), is_disk, number, now))
    }

    pub fn make_pipe(self, path: &Path) -> Result<()> {
        self.change(|volume, now| volume.make_pipe(path.bytes(), now))
    }

    pub fn read_link(self, path: &Path, out: &mut [u8]) -> Result<usize> {
        let link = self.volume.find_link(path.bytes())?;
        let target = self.volume.target(&link.inode)?;
        let len = target.len().min(out.len());
        out[..len].copy_from_slice(&target[..len]);
        Ok(len)
    }

    pub fn add_name(self, path: &Path, new: &Path) -> Result<()> {
        self.change(|volume, now| volume.link(path.bytes(), new.bytes(), now))
    }

    pub fn rename(self, path: &Path, new: &Path, flags: c_int) -> Result<()> {
        self.change(|volume, now| match flags {
            0 | KEEPS_TARGET => volume.rename(path.bytes(), new.bytes(), flags == 0, now),
            EXCHANGES => volume.exchange(path.bytes(), new.bytes(), now),
            _ => Err(ext2::Error::Unsupported),
        })
    }

    pub fn resize(self, path: &Path, size: u64) -> Result<()> {
        self.change(|volume, now| volume.resize(path.bytes(), size, now))
    }

    pub fn punch(self, path: &Path, offset: u64, len: u64) -> Result<u32> {
        self.change(|volume, _| volume.punch(path.bytes(), offset, len))
    }

    pub fn seek(self, path: &Path, from: u64, to_hole: bool) -> Result<Option<u64>> {
        Ok(self.volume.seek(&self.find(path)?, from, to_hole)?)
    }

    pub fn list_runs(self, path: &Path, show: &mut dyn FnMut(Run) -> bool) -> Result<()> {
        let file = self.find(path)?;
        Ok(self.volume.list_runs(&file, |run| {
            let ext2::Run { offset_in_file, offset_on_disk, bytes } = run;
            show(Run { offset_in_file, offset_on_disk, bytes })
        })?)
    }

    pub fn change_inode(self, path: &Path, change: impl FnOnce(&mut ext2::Inode)) -> Result<()> {
        self.change(|volume, now| volume.change_inode(path.bytes(), now, change))
    }

    pub fn attribute(self, path: &Path, name: &[u8], out: &mut [u8]) -> Result<usize> {
        Ok(self.volume.attribute(&self.find(path)?, name, |value| {
            out.iter_mut().zip(value).for_each(|(to, byte)| *to = *byte);
            value.len()
        })?)
    }

    pub fn list_attributes(self, path: &Path, out: &mut [u8]) -> Result<usize> {
        let mut places = out.iter_mut();
        let mut len = 0;
        self.volume.list_attributes(&self.find(path)?, |part| {
            places.by_ref().zip(part).for_each(|(to, byte)| *to = *byte);
            len += part.len();
        })?;
        Ok(len)
    }

    pub fn set_attribute(self, path: &Path, name: &[u8], value: Option<&[u8]>) -> Result<()> {
        self.change(|volume, _| match value {
            Some(value) => volume.set_attribute(path.bytes(), name, value),
            None => volume.remove_attribute(path.bytes(), name),
        })
    }
}
