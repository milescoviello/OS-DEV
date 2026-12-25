use alloc::vec::Vec;

use desktop::Path;
use desktop::system::{Entry, Files};

use super::Kernel;
use crate::files;
use crate::native_calls::packed_files::read_start;
use crate::storage::boot_volume;

const MOST_FILES: usize = 256;
const LARGEST_COPIED: usize = 4 << 20;

impl Files for Kernel {
    fn list(&mut self, directory: &[u8]) -> Vec<Entry> {
        let mut entries = Vec::new();
        if entries.try_reserve_exact(MOST_FILES).is_err() {
            return entries;
        }
        let listed = files::list(directory, &mut |entry| {
            let (date, time) = entry.date_and_time;
            let mut name = Path::new(entry.name);
            if entry.is_directory && !entry.name.ends_with(b"/") {
                name.add(b"/");
            }
            entries.push(Entry { name, bytes: entry.size, date, time });
            entries.len() < MOST_FILES
        });
        if listed.is_err() {
            entries.clear();
        }
        entries
    }

    fn copy_file(&mut self, from: &[u8], to: &[u8]) -> bool {
        read_start(from, LARGEST_COPIED).is_some_and(|data| files::write(to, &data).is_ok())
    }

    fn remove(&mut self, path: &[u8]) {
        let _ = files::remove(path);
    }

    fn rename(&mut self, path: &[u8], name: &[u8]) {
        let _ = boot_volume::rename(path, name);
    }

    fn make_directory(&mut self, path: &[u8]) {
        let _ = files::make_directory(path);
    }
}
