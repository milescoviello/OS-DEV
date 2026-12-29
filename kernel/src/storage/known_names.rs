use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use disk::ext2::{Child, KnownNames, NameIn};

use crate::lock::Lock;
use crate::log;
use crate::memory::frames;
use crate::once::Once;

const PLACES: usize = 4;
const LONGEST: usize = 48;
const SETS_PER_GIB: u64 = 512;
const MOST_SETS: u64 = 8192;

#[derive(Clone, Copy)]
struct Known {
    directory: u32,
    child: Option<Child>,
    volume: u32,
    len: u8,
    name: [u8; LONGEST],
}

type Set = [Option<Known>; PLACES];

pub struct Names {
    sets: Once<Vec<Lock<Set>>>,
    found: AtomicU64,
    absent: AtomicU64,
    unknown: AtomicU64,
}

pub static NAMES: Names = Names::new();

impl Known {
    fn new(name: NameIn, child: Option<Child>) -> Option<Self> {
        let mut bytes = [0; LONGEST];
        bytes.get_mut(..name.name.len())?.copy_from_slice(name.name);
        Some(Self {
            directory: name.directory.get(),
            child,
            volume: name.volume,
            len: name.name.len() as u8,
            name: bytes,
        })
    }

    fn is(&self, name: NameIn) -> bool {
        self.directory == name.directory.get()
            && self.volume == name.volume
            && self.name[..self.len.into()] == *name.name
    }
}

fn hash(name: NameIn) -> usize {
    const FACTOR: u64 = 0x9E37_79B9_7F4A_7C15;
    let start = u64::from(name.directory.get()) << 8 | u64::from(name.volume);
    let mix = |hash: u64, part: &[u8]| {
        let mut word = [0; 8];
        word[..part.len()].copy_from_slice(part);
        (hash ^ u64::from_le_bytes(word)).wrapping_mul(FACTOR).rotate_left(29)
    };
    name.name.chunks(8).fold(start.wrapping_mul(FACTOR), mix) as usize
}

impl Names {
    const fn new() -> Self {
        Self { sets: Once::new(), found: AtomicU64::new(0), absent: AtomicU64::new(0), unknown: AtomicU64::new(0) }
    }

    fn make_room(&self, sets: usize) {
        let mut empty = Vec::new();
        if empty.try_reserve_exact(sets).is_ok() {
            empty.resize_with(sets, || Lock::new([None; PLACES]));
        }
        self.sets.get(|| empty);
    }

    fn set(&self, name: NameIn) -> Option<&Lock<Set>> {
        let sets = self.sets.done().filter(|sets| !sets.is_empty())?;
        sets.get(hash(name) % sets.len())
    }
}

fn place_in(set: &Set, name: NameIn) -> Option<usize> {
    set.iter().position(|known| known.as_ref().is_some_and(|known| known.is(name)))
}

impl KnownNames for Names {
    fn get(&self, name: NameIn) -> Option<Option<Child>> {
        let known = self.set(name).and_then(|set| {
            let mut set = set.lock();
            let place = place_in(&set, name)?;
            let child = set[place].as_ref()?.child;
            if place > 0 {
                set.swap(place, place - 1);
            }
            Some(child)
        });
        let counter = match known {
            Some(Some(_)) => &self.found,
            Some(None) => &self.absent,
            None => &self.unknown,
        };
        counter.fetch_add(1, Relaxed);
        known
    }

    fn keep(&self, name: NameIn, child: Option<Child>, is_true: &dyn Fn() -> bool) {
        let (Some(set), Some(known)) = (self.set(name), Known::new(name, child)) else { return };
        let mut set = set.lock();
        if is_true() {
            let place = place_in(&set, name).unwrap_or(PLACES - 1);
            set[..=place].rotate_right(1);
            set[0] = Some(known);
        }
    }

    fn forget(&self, name: NameIn) {
        let Some(set) = self.set(name) else { return };
        let mut set = set.lock();
        if let Some(place) = place_in(&set, name) {
            set[place] = None;
        }
    }
}

pub fn forget_all() {
    NAMES.sets.done().into_iter().flatten().for_each(|set| *set.lock() = [None; PLACES]);
}

pub fn start() {
    let sets = ((frames::bytes_free() * SETS_PER_GIB) >> 30).clamp(SETS_PER_GIB, MOST_SETS);
    NAMES.make_room(sets as usize);
}

pub fn log_use() {
    let Names { found, absent, unknown, .. } = &NAMES;
    let [found, absent, unknown] = [found, absent, unknown].map(|counter| counter.load(Relaxed));
    log!("[budget]   names    {found} found in the cache, {absent} known to be absent, {unknown} looked up");
}

#[cfg(test)]
mod tests {
    extern crate std;

    use core::sync::atomic::{AtomicU32, Ordering::SeqCst};
    use std::format;

    use disk::ext2::{InodeNumber, Kind};

    use super::*;

    fn child(number: u32) -> Option<Child> {
        InodeNumber::new(number).map(|number| Child { number, kind: Kind::Other })
    }

    fn name_in(directory: u32, name: &[u8]) -> NameIn<'_> {
        NameIn { volume: 1, directory: InodeNumber::new(directory).expect("not 0"), name }
    }

    fn names(sets: usize) -> Names {
        let names = Names::new();
        names.make_room(sets);
        names
    }

    #[test]
    fn a_name_belongs_to_its_directory_and_can_be_absent() {
        let names = names(16);
        names.keep(name_in(2, b"lib"), child(77), &|| true);
        names.keep(name_in(3, b"lib"), None, &|| true);
        names.keep(name_in(4, b"lib"), child(5), &|| false);
        names.keep(name_in(5, &[b'x'; LONGEST + 1]), child(5), &|| true);
        assert_eq!(names.get(name_in(2, b"lib")), Some(child(77)));
        assert_eq!(names.get(name_in(3, b"lib")), Some(None));
        assert_eq!(names.get(name_in(4, b"lib")), None);
        assert_eq!(names.get(name_in(5, &[b'x'; LONGEST + 1])), None);
        names.forget(name_in(2, b"lib"));
        assert_eq!((names.get(name_in(2, b"lib")), names.get(name_in(3, b"lib"))), (None, Some(None)));
    }

    #[test]
    fn the_name_that_was_used_last_stays() {
        let names = names(1);
        let name = |number: u32| format!("file{number}");
        for number in 1..100 {
            names.keep(name_in(2, name(number).as_bytes()), child(number), &|| true);
            assert_eq!(names.get(name_in(2, b"file1")), Some(child(1)));
        }
        assert_eq!(names.get(name_in(2, b"file99")), Some(child(99)));
        assert_eq!(names.get(name_in(2, b"file90")), None);
    }

    #[test]
    fn no_thread_finds_what_was_true_before_the_last_change() {
        const NAMES: u32 = 300;
        const LOOKUPS: u32 = 40_000;
        let names = names(32);
        let (version, disk) = (AtomicU32::new(0), [const { AtomicU32::new(1) }; NAMES as usize]);
        std::thread::scope(|scope| {
            for thread in 0..6 {
                let (names, version, disk) = (&names, &version, &disk);
                scope.spawn(move || {
                    for lookup in 0..LOOKUPS {
                        let number = (thread * 7 + lookup).wrapping_mul(0x9E37_79B1) >> 8;
                        let place = (number % NAMES) as usize;
                        let text = format!("name{place}");
                        let name = name_in(2, text.as_bytes());
                        let before = disk[place].load(SeqCst);
                        let found = names.get(name).unwrap_or_else(|| {
                            let now = version.load(SeqCst);
                            let found = child(disk[place].load(SeqCst));
                            names.keep(name, found, &|| version.load(SeqCst) == now);
                            found
                        });
                        let found = found.expect("never absent").number.get();
                        assert!(found + 1 >= before, "{text} was {before} already, and {found} was found");
                    }
                });
            }
            let (names, version, disk) = (&names, &version, &disk);
            scope.spawn(move || {
                for change in 0..LOOKUPS {
                    let place = (change.wrapping_mul(0x9E37_79B1) >> 8) % NAMES;
                    disk[place as usize].fetch_add(1, SeqCst);
                    version.fetch_add(1, SeqCst);
                    names.forget(name_in(2, format!("name{place}").as_bytes()));
                }
            });
        });
        for (place, number) in disk.iter().enumerate() {
            let known = names.get(name_in(2, format!("name{place}").as_bytes()));
            assert!(known.is_none_or(|known| known == child(number.load(Relaxed))), "name{place}");
        }
    }
}
