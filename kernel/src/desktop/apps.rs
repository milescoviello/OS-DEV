use alloc::vec::Vec;

use desktop::system::Apps;
use desktop::{Installed, Path, Picture, entry};

use super::Kernel;
use crate::files;
use crate::lock::Lock;
use crate::native_calls::packed_files::read_start;
use crate::processes::start;

const ENTRIES: &[u8] = b"/disk2/usr/share/applications/";
const MOST_ENTRIES: usize = 300;

static UNREAD: Lock<Option<Vec<Path>>> = Lock::new(None);

fn entries() -> Vec<Path> {
    let mut names = Vec::new();
    let listed = files::list(ENTRIES, &mut |entry| {
        let is_kept = entry.name.ends_with(b".desktop") && names.try_reserve(1).is_ok();
        if is_kept {
            names.push(Path::new(entry.name));
        }
        names.len() < MOST_ENTRIES
    });
    if listed.is_err() {
        names.clear();
    }
    names
}

fn next_entry() -> Option<Path> {
    if UNREAD.lock().is_none() {
        let entries = entries();
        UNREAD.lock().get_or_insert(entries);
    }
    UNREAD.lock().as_mut()?.pop()
}

fn picture(name: &[u8]) -> Option<Picture> {
    const LARGEST: usize = 512 << 10;
    const PLACES: [&[u8]; 7] = [
        b"icons/hicolor/48x48/apps/",
        b"icons/hicolor/64x64/apps/",
        b"icons/hicolor/scalable/apps/",
        b"icons/hicolor/128x128/apps/",
        b"icons/hicolor/256x256/apps/",
        b"icons/hicolor/32x32/apps/",
        b"pixmaps/",
    ];
    let decoded = |path: &Path| {
        let image = image::decode(&read_start(path.get(), LARGEST)?)?;
        Picture::new(&image.rgba, [image.width, image.height])
    };
    if name.starts_with(b"/") {
        return decoded(&Path::join(&[b"/disk2", name]));
    }
    let paths = PLACES.into_iter().flat_map(|place| {
        [&b".png"[..], b".svg"].map(|ending| Path::join(&[b"/disk2/usr/share/", place, name, ending]))
    });
    paths.filter(|path| files::status(path.get(), true).is_ok()).find_map(|path| decoded(&path))
}

fn is_there(installed: &Installed) -> bool {
    let needs = installed.needs.get();
    !needs.starts_with(b"/") || files::status(Path::join(&[b"/disk2", needs]).get(), true).is_ok()
}

impl Apps for Kernel {
    fn next_installed(&mut self) -> Option<(Installed, Option<Picture>)> {
        const LONGEST: usize = 64 << 10;
        while let Some(name) = next_entry() {
            let text = read_start(Path::join(&[ENTRIES, name.get()]).get(), LONGEST).unwrap_or_default();
            let id = name.get().strip_suffix(b".desktop").unwrap_or(name.get());
            if let Some(installed) = entry::parse(id, &text).filter(is_there) {
                let picture = picture(installed.icon.get());
                return Some((installed, picture));
            }
        }
        None
    }

    fn run(&mut self, installed: &Installed) {
        let quiet: &[u8] = if installed.is_for_terminal { b"" } else { b" > /dev/null 2>&1 < /dev/null" };
        let command = [b"exec ", installed.command.get(), quiet].concat();
        let directory = Path::join(&[b"/disk2", installed.directory.get()]);
        start::start_next_in(if installed.directory.is_empty() { b"/disk2/root" } else { directory.get() });
        start::linux_in_own_window(b"/disk2/bin/sh", &[b"-c", &command]);
    }
}
