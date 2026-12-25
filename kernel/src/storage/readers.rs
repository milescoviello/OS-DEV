use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use capi::export;

use super::mount::{Files, first_ext2_volume};
use crate::bindings::fatvol_dirent;
use crate::log;
use crate::task::threads::run_in_parallel;

const THREADS: usize = 8;
const READS_PER_THREAD: u32 = 4000;
/// More than the path cache holds, so that the threads push out what the others look for.
const MOST_PLACES: usize = 800;
const FEWEST_PLACES: usize = 300;
const LISTED_AT_ONCE: usize = 1024;
const LEN: usize = 512;
const BETWEEN_PLACES: usize = 8 << 20;
const DIRECTORIES: [&[u8]; 6] = [
    b"usr/share/mime/application",
    b"usr/share/mime/text",
    b"usr/lib64/firefox",
    b"usr/lib64",
    b"usr/bin",
    b"etc/fonts/conf.avail",
];

struct Place {
    path: Vec<u8>,
    offset: u64,
    hash: u64,
}

fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(bytes.len() as u64, |hash, &byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3))
}

fn read(files: Files, path: &[u8], offset: u64) -> Option<u64> {
    let mut out = [0; LEN];
    files.read(path, offset, &mut out).filter(|&len| len != 0).map(|len| hash(&out[..len]))
}

/// Two places with the same content could be mixed up without anyone noticing.
fn add_places(files: Files, directory: &[u8], entry: &fatvol_dirent, places: &mut Vec<Place>) {
    let name = entry.name.iter().map(|byte| byte.cast_unsigned()).take_while(|&byte| byte != 0);
    let path: Vec<u8> = directory.iter().copied().chain(*b"/").chain(name).collect();
    for offset in (0..entry.size as usize).step_by(BETWEEN_PLACES) {
        let Some(hash) = read(files, &path, offset as u64) else { return };
        if places.len() < MOST_PLACES && places.iter().all(|place| place.hash != hash) {
            places.push(Place { path: path.clone(), offset: offset as u64, hash });
        }
    }
}

fn find_places(files: Files) -> Vec<Place> {
    let mut places = Vec::new();
    let mut entries = alloc::vec![fatvol_dirent { name: [0; 256], size: 0, is_dir: 0 }; LISTED_AT_ONCE];
    for directory in DIRECTORIES {
        let count = files.list(directory, &mut entries).unwrap_or(0);
        for entry in entries[..count].iter().filter(|entry| entry.is_dir == 0) {
            add_places(files, directory, entry, &mut places);
        }
    }
    places
}

fn check() {
    let Some(files) = first_ext2_volume() else { return log!("READERS: SKIP (no ext2 volume)") };
    let places = find_places(files);
    if places.len() < FEWEST_PLACES {
        return log!("READERS: SKIP (only {} places to read)", places.len());
    }
    let (failed, wrong) = (AtomicU64::new(0), AtomicU64::new(0));
    run_in_parallel::<THREADS>(&|thread| {
        let mut state = thread as u32 + 1;
        for _ in 0..READS_PER_THREAD {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let place = &places[(state >> 8) as usize % places.len()];
            match read(files, &place.path, place.offset) {
                None => _ = failed.fetch_add(1, Relaxed),
                Some(hash) => _ = wrong.fetch_add((hash != place.hash).into(), Relaxed),
            }
        }
    });
    let (failed, wrong) = (failed.into_inner(), wrong.into_inner());
    let result = if failed + wrong == 0 { "PASSED" } else { "FAILED" };
    let reads = THREADS as u32 * READS_PER_THREAD;
    log!(
        "READERS: {reads} reads of {} places by {THREADS} threads: {failed} failed, {wrong} wrong -- {result}",
        places.len()
    );
}

export! {
    fn blockdev_readers_check() { check() }
}
