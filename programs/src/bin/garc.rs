#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use codec::{gzip, tar, zip};
use programs::pager::Pager;
use ulib::Color::*;
use ulib::console::write;
use ulib::keys::ESCAPE;
use ulib::{clear, files, poll_key, print, program, set_color, sleep_ms};

const LARGEST: usize = 4 << 20;

struct Entry {
    name: Vec<u8>,
    size: Option<usize>,
}

struct Archive {
    name: Vec<u8>,
    is_zip: bool,
    entries: Vec<Entry>,
    status: String,
}

fn read_entries<'a>(entries: impl Iterator<Item = codec::Entry<'a>>) -> Vec<Entry> {
    entries.map(|entry| Entry { name: entry.name.into(), size: (!entry.is_directory).then_some(entry.size) }).collect()
}

fn is_tar(data: &[u8]) -> bool {
    data.get(257..262) == Some(b"ustar")
}

fn unpacked(data: &[u8]) -> Option<Vec<u8>> {
    let mut room = Vec::new();
    room.try_reserve_exact(LARGEST).ok()?;
    room.resize(LARGEST, 0);
    let len = gzip::decompress(data, &mut room)?;
    room.truncate(len);
    Some(room)
}

fn list(data: &[u8]) -> Result<Vec<Entry>, &'static str> {
    const GZIP: &[u8] = &[0x1F, 0x8B];
    if data.starts_with(b"PK") {
        return zip::list(data).map(read_entries).ok_or("not a zip/tar archive");
    }
    let unpacked = if data.starts_with(GZIP) { Some(unpacked(data).ok_or("gunzip failed")?) } else { None };
    let data = unpacked.as_deref().unwrap_or(data);
    if is_tar(data) { Ok(read_entries(tar::list(data))) } else { Err("not a zip/tar archive") }
}

impl Archive {
    fn open(name: &[u8]) -> Self {
        let data = files::read_start(name, LARGEST).filter(|data| !data.is_empty());
        let entries = data.as_deref().ok_or("cannot read file").and_then(list);
        let is_zip = data.is_some_and(|data| data.starts_with(b"PK"));
        let (entries, status) = match entries {
            Ok(entries) => {
                let total: usize = entries.iter().filter_map(|entry| entry.size).sum();
                let word = if entries.len() == 1 { "entry" } else { "entries" };
                let status = format!("{} {word}, {total} bytes uncompressed", entries.len());
                (entries, status)
            }
            Err(message) => (Vec::new(), message.into()),
        };
        Self { name: name.into(), is_zip, entries, status }
    }

    fn extract(&mut self) {
        let is_done = if self.is_zip { files::extract_zip(&self.name) } else { files::extract_tar(&self.name) };
        self.status = if is_done { "extracted to the root directory" } else { "extract failed" }.into();
    }

    fn show(&self, pager: &Pager) {
        clear();
        print!(in Cyan, " archive ");
        print!(in White, "");
        write(&self.name);
        print!(in Grey, "   {}", self.status);
        print!(in Green, "\n\n");
        for index in pager.shown() {
            let Some(Entry { name, size }) = self.entries.get(index) else {
                print!("\n");
                continue;
            };
            if let Some(size) = size {
                print!(in Yellow, "{size:10}  ");
                set_color(White);
            } else {
                print!(in Blue, "    <dir>   ");
            }
            write(name);
            print!(in Green, "\n");
        }
        print!(in Grey, " up/dn scroll  x extract-all  Esc quit");
        set_color(Green);
    }
}

fn run() {
    let mut room = [0; 63];
    let mut archive = Archive::open(match &*program::argument(&mut room) {
        [] | b"demo" => b"TEST.ZIP",
        name => name,
    });
    let mut pager = Pager::new(18);
    archive.show(&pager);
    loop {
        match poll_key() {
            Some(ESCAPE | b'q') => return clear(),
            Some(b'x') => archive.extract(),
            Some(key) if pager.press(key, archive.entries.len()) => {}
            Some(_) => continue,
            None => {
                sleep_ms(15);
                continue;
            }
        }
        archive.show(&pager);
    }
}

ulib::main!(run);
