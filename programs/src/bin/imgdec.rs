#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;

use ulib::{files, print, process};

const NAMES: [&str; 7] = ["TEST.PNG", "ICON.PNG", "PHOTO.JPG", "ANIM.GIF", "LOGO.SVG", "ICON.SVG", "GRAD.SVG"];

fn format_name(data: &[u8]) -> &'static str {
    match data {
        [0x89, b'P', ..] => "PNG",
        [b'G', b'I', ..] => "GIF",
        [0xFF, 0xD8, ..] => "JPEG",
        [b'B', b'M', ..] => "BMP",
        [b'<', ..] => "SVG",
        [b'R', _, _, _, _, _, _, _, b'W', ..] => "WEBP",
        _ => "unknown",
    }
}

fn describe(name: &str) -> Option<String> {
    const MOST_BYTES: usize = 512 << 10;
    let data = files::read_start(name, MOST_BYTES).filter(|data| !data.is_empty())?;
    let result = image::decode(&data).map_or(" decode FAILED".into(), |image| {
        let add = |sum: u64, &byte: &u8| sum.wrapping_mul(31).wrapping_add(byte.into());
        let checksum = image.rgba.iter().fold(0, add) & 0x7FFF_FFFF;
        format!(" {}x{} checksum={checksum}", image.width, image.height)
    });
    Some(format!("{name}: {}{result}\n", format_name(&data)))
}

fn run() {
    process::promise_only("stdio rpath wpath");
    let mut report = String::from("from-scratch image decoders, now running in RING 3 (not the kernel):\n\n");
    report.extend(NAMES.into_iter().filter_map(describe));
    print!("{report}");
    files::write("IMGDEC.TXT", report.as_bytes());
}

ulib::main!(run);
