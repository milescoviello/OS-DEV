use alloc::vec::Vec;
use core::ops::Deref;

use disk::ext2;

use super::{Path, binds, directory, shared_pages, watch};
use crate::lock::Lock;
use crate::log;
use crate::storage::mount;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub mount: usize,
    pub inode: u32,
}

struct Open {
    place: Place,
    users: usize,
    name: Path,
    lost_its_name: bool,
}

static OPEN: Lock<Vec<Open>> = Lock::new(Vec::new());
static TO_DELETE: Lock<Vec<Place>> = Lock::new(Vec::new());

/// Where an open file is, whatever happens to its name meanwhile. On a volume without inodes it is only the name.
pub struct OpenPath {
    path: Path,
    place: Option<Place>,
}

/// The driver asks when a file loses its last name, and keeps the file if the answer is yes.
pub fn is_open(mount: u32, inode: u32) -> bool {
    let place = Place { mount: mount as usize, inode };
    let mut open = OPEN.lock();
    if let Some(file) = open.iter_mut().find(|file| file.place == place) {
        file.lost_its_name = true;
        return true;
    }
    drop(open);
    forget_pages(place);
    false
}

/// The next file gets the number of one that is deleted.
fn forget_pages(place: Place) {
    if let Some(path) = by_number(place) {
        shared_pages::forget(&path);
    }
}

pub fn is_any_open(mount: usize) -> bool {
    OPEN.lock().iter().any(|file| file.place.mount == mount)
}

pub fn is_in_use(name: &[u8]) -> bool {
    place_of(name).is_some_and(|place| OPEN.lock().iter().any(|file| file.place == place))
}

pub fn place_of(name: &[u8]) -> Option<Place> {
    super::status_and_place(name).ok()?.1
}

pub fn has_new_name(place: Place, name: &Path) {
    if let Some(file) = OPEN.lock().iter_mut().find(|file| file.place == place) {
        file.name = name.clone();
    }
}

/// A path that does not go on to the target when it leads to a symbolic link.
pub fn to_link_itself(name: &Path) -> Path {
    let found = binds::resolve(name.bytes()).ok().and_then(|name| {
        let (system, path) = directory::find(&name).ok()?;
        by_number(system.place_of_link(&path)?)
    });
    found.unwrap_or_else(|| name.clone())
}

pub fn lasting(name: &[u8]) -> Option<Path> {
    by_number(place_of(name)?)
}

fn by_number(place: Place) -> Option<Path> {
    let number = ext2::path_of(ext2::InodeNumber::new(place.inode)?);
    Path::new(&[alloc::format!("/disk{}/", place.mount + 1).as_bytes(), &number]).ok()
}

fn add_user(place: Place, name: &Path) -> Option<()> {
    let mut open = OPEN.lock();
    if let Some(file) = open.iter_mut().find(|file| file.place == place) {
        file.users += 1;
        return Some(());
    }
    open.try_reserve(1).ok()?;
    open.push(Open { place, users: 1, name: name.clone(), lost_its_name: false });
    Some(())
}

impl OpenPath {
    pub fn without_inode(name: &[u8]) -> Option<Self> {
        Some(Self { path: Path::new(&[name]).ok()?, place: None })
    }

    pub fn new(name: &[u8]) -> Option<Self> {
        Self::at(name, place_of(name))
    }

    pub fn at(name: &[u8], place: Option<Place>) -> Option<Self> {
        let name = Path::new(&[name]).ok()?;
        let Some(place) = place else { return Some(Self { path: name, place: None }) };
        let path = by_number(place)?;
        add_user(place, &name)?;
        Some(Self { path, place: Some(place) })
    }

    pub fn has_inode(&self) -> bool {
        self.place.is_some()
    }

    pub fn name(&self) -> Path {
        let open = OPEN.lock();
        let file = self.place.and_then(|place| open.iter().find(|file| file.place == place));
        file.map_or(&self.path, |file| &file.name).clone()
    }
}

impl Deref for OpenPath {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl PartialEq for OpenPath {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

impl Drop for OpenPath {
    fn drop(&mut self) {
        let Some(place) = self.place else { return };
        let mut open = OPEN.lock();
        let Some(index) = open.iter().position(|file| file.place == place) else { return };
        open[index].users -= 1;
        if open[index].users > 0 {
            return;
        }
        let file = open.swap_remove(index);
        drop(open);
        if file.lost_its_name {
            if let Ok(name) = binds::resolve(file.name.bytes()) {
                watch::tell_gone(name.bytes());
            }
            let mut to_delete = TO_DELETE.lock();
            if to_delete.try_reserve(1).is_ok() {
                to_delete.push(place);
            }
        }
    }
}

/// The last user can go where nobody may wait for a disk, so a task of its own deletes the files.
pub fn delete_unused() {
    while let Some(place) = { TO_DELETE.lock().pop() } {
        forget_pages(place);
        let Place { mount, inode } = place;
        if mount::nth(mount).and_then(|mount| mount.delete_unnamed(inode)).is_none() {
            log!("[files] inode {inode} of disk{} could not be deleted", mount + 1);
        }
    }
}
