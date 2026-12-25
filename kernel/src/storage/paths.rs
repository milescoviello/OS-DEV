use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use disk::Disk;
use disk::ext2::{Error, InodeNumber, Node, Result, Volume};

use crate::lock::Lock;
use crate::log;

const SETS: usize = 64;
const PLACES: usize = 4;
const LONGEST: usize = 128;

#[derive(Clone, Copy)]
struct Key<'a> {
    mount: usize,
    version: u32,
    path: &'a [u8],
}

#[derive(Clone, Copy)]
struct Known {
    mount: usize,
    version: u32,
    path: [u8; LONGEST],
    len: usize,
    result: Result<InodeNumber>,
    used: u32,
}

struct Set {
    places: [Option<Known>; PLACES],
    uses: u32,
}

struct Paths {
    sets: [Lock<Set>; SETS],
    found: AtomicU64,
    absent: AtomicU64,
    walked: AtomicU64,
}

static PATHS: Paths = Paths::new();

impl Known {
    fn new(key: Key, result: Result<InodeNumber>, used: u32) -> Option<Self> {
        let Key { mount, version, path } = key;
        let mut bytes = [0; LONGEST];
        bytes.get_mut(..path.len())?.copy_from_slice(path);
        Some(Self { mount, version, path: bytes, len: path.len(), result, used })
    }

    fn is(&self, key: Key) -> bool {
        self.version == key.version && self.mount == key.mount && self.path[..self.len] == *key.path
    }
}

impl Set {
    fn get(&mut self, key: Key) -> Option<Result<InodeNumber>> {
        self.uses = self.uses.wrapping_add(1);
        let known = self.places.iter_mut().flatten().find(|known| known.is(key))?;
        known.used = self.uses;
        Some(known.result)
    }

    fn put(&mut self, key: Key, result: Result<InodeNumber>) {
        let uses = self.uses;
        let age = |place: &Option<Known>| place.as_ref().map_or(u32::MAX, |known| uses.wrapping_sub(known.used));
        let known = Known::new(key, result, uses);
        if let (Some(place), Some(_)) = (self.places.iter_mut().max_by_key(|place| age(place)), &known) {
            *place = known;
        }
    }
}

impl Paths {
    const fn new() -> Self {
        Self {
            sets: [const { Lock::new(Set { places: [None; PLACES], uses: 0 }) }; SETS],
            found: AtomicU64::new(0),
            absent: AtomicU64::new(0),
            walked: AtomicU64::new(0),
        }
    }

    fn find(&self, key: Key, walk: impl FnOnce() -> Result<InodeNumber>) -> Result<InodeNumber> {
        let hash = key.path.iter().fold(key.mount, |hash, &byte| (hash ^ usize::from(byte)).wrapping_mul(0x0100_0193));
        let set = &self.sets[(hash >> 8) % SETS];
        let known = set.lock().get(key);
        let counter = match known {
            Some(Ok(_)) => &self.found,
            Some(Err(_)) => &self.absent,
            None => &self.walked,
        };
        counter.fetch_add(1, Relaxed);
        known.unwrap_or_else(|| {
            let result = walk();
            if !result.is_err_and(Error::is_of_the_disk) {
                set.lock().put(key, result);
            }
            result
        })
    }
}

/// When a name changed in the meantime, the inode can belong to another file by now.
pub fn find(mount: usize, volume: &Volume<impl Disk>, path: &[u8]) -> Result<Node> {
    loop {
        let version = volume.names_version();
        let walk = || volume.find(path).map(|node| node.number);
        let result = PATHS.find(Key { mount, version, path }, walk).and_then(|number| volume.node(number));
        if volume.names_version() == version {
            return result;
        }
    }
}

pub fn log_use() {
    let [found, absent, walked] = [&PATHS.found, &PATHS.absent, &PATHS.walked].map(|counter| counter.load(Relaxed));
    if found + absent + walked != 0 {
        log!("[budget]   paths    {found} found in the cache, {absent} known to be absent, {walked} walked");
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use core::sync::atomic::AtomicU32;
    use std::format;

    use super::*;

    const THREADS: u32 = 8;
    const LOOKUPS: u32 = 40_000;
    const NAMES: u32 = 800;

    fn number(name: u32, version: u32) -> Result<InodeNumber> {
        InodeNumber::new((name % 3) * (name + 1 + version * NAMES)).ok_or(Error::NotFound)
    }

    #[test]
    fn threads_find_what_the_version_they_saw_holds() {
        let paths = Paths::new();
        let current = AtomicU32::new(0);
        std::thread::scope(|scope| {
            for thread in 0..THREADS {
                let (paths, current) = (&paths, &current);
                scope.spawn(move || {
                    for lookup in 0..LOOKUPS {
                        let name = (thread * 7 + lookup).wrapping_mul(0x9E37_79B1) >> 8;
                        let name = if lookup % 2 == 0 { name % NAMES } else { name % 40 };
                        let path = format!("usr/share/some-directory/file-{name}");
                        let version = current.load(Relaxed);
                        let key = Key { mount: 0, version, path: path.as_bytes() };
                        assert_eq!(paths.find(key, || number(name, version)), number(name, version), "{path}");
                        if lookup % 5000 == 0 {
                            current.fetch_add(1, Relaxed);
                        }
                    }
                });
            }
        });
        assert!(paths.found.load(Relaxed) > 0 && paths.absent.load(Relaxed) > 0);
    }

    #[test]
    fn a_disk_that_failed_is_asked_again() {
        let paths = Paths::new();
        let key = Key { mount: 0, version: 0, path: b"file" };
        assert_eq!(paths.find(key, || Err(Error::DiskFailed)), Err(Error::DiskFailed));
        assert_eq!(paths.find(key, || number(1, 0)), number(1, 0));
        assert_eq!(paths.find(key, || unreachable!()), number(1, 0));
        assert_eq!(paths.find(Key { mount: 1, ..key }, || Err(Error::NotFound)), Err(Error::NotFound));
    }
}
