#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;

use ulib::Color::*;
use ulib::console::write;
use ulib::files::{self, Hash};
use ulib::keys::{ESCAPE, wait_for_key};
use ulib::{clear, print, program, set_color};

const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(data: &[u8]) -> String {
    let letters = data.chunks(3).flat_map(|group| {
        let bits = group.iter().fold(0, |bits, &byte| bits << 8 | u32::from(byte)) << (8 * (3 - group.len()));
        (0..4).map(
            move |index| {
                if index > group.len() { '=' } else { LETTERS[(bits >> (18 - 6 * index) & 63) as usize].into() }
            },
        )
    });
    letters.collect()
}

fn print_wrapped(text: &[u8]) {
    const LINE: usize = 64;
    for (index, line) in text.chunks(LINE).enumerate() {
        if index > 0 {
            print!("\n          ");
        }
        write(line);
    }
    print!("\n");
}

fn print_hash(name: &[u8], kind: Hash) {
    print!(in Teal, "");
    print_wrapped(files::hash(name, kind, &mut [0; 160]).unwrap_or(b"(unavailable)"));
}

fn show(name: &[u8]) {
    const MOST_BYTES: usize = 2 << 20;
    const SHOWN_BYTES: usize = 6141;
    clear();
    print!(in Cyan, " hash ");
    print!(in White, "");
    write(name);
    let Some(data) = files::read_start(name, MOST_BYTES) else {
        print!(in Red, "   cannot read file\n");
        return set_color(Green);
    };
    print!(in Grey, "   {} bytes\n\n", data.len());
    print!(in Blue, " CRC-32   ");
    print!(in Yellow, "{:08x}\n\n", codec::crc32(&data));
    print!(in Blue, " SHA-256  ");
    print_hash(name, Hash::Sha256);
    print!(in Blue, "\n SHA-512  ");
    print_hash(name, Hash::Sha512);
    print!(in Blue, "\n base64   ");
    print!(in White, "");
    print_wrapped(base64(&data[..data.len().min(SHOWN_BYTES)]).as_bytes());
    print!(in Grey, "\n Esc quit");
    set_color(Green);
}

fn run() {
    let mut room = [0; 63];
    show(match &*program::argument(&mut room) {
        [] | b"demo" => b"README.TXT",
        name => name,
    });
    while !matches!(wait_for_key(), ESCAPE | b'q') {}
    clear();
}

ulib::main!(run);
