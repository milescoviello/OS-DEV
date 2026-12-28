extern crate std;

use std::vec;
use std::vec::Vec;

use testkit::{Fold, Recording, Rng};

use super::*;

const SIZE: usize = 4096;
const PARTS: usize = 5;
const FIXED_AT: u64 = 0x4000_0000;

fn put(image: &mut [u8], at: usize, value: u64, len: usize) {
    image[at..at + len].copy_from_slice(&value.to_le_bytes()[..len]);
}

fn put_part(image: &mut [u8], index: usize, kind: u32, access: u32, place: [u64; 4]) {
    let at = HEADER + index * PART_HEADER;
    let [offset, address, stored, size] = place;
    put(image, at, u64::from(kind), 4);
    put(image, at + 4, u64::from(access), 4);
    for (field, value) in [(8, offset), (16, address), (32, stored), (40, size)] {
        put(image, at + field, value, 8);
    }
}

fn program(can_move: bool) -> Vec<u8> {
    let mut image = vec![0; SIZE];
    image[..7].copy_from_slice(b"\x7FELF\x02\x01\x01");
    for (at, value, len) in [(16, if can_move { 3 } else { 2 }, 2), (24, 0x1040, 8), (32, 64, 8), (54, 56, 2)] {
        put(&mut image, at, value, len);
    }
    put(&mut image, 56, PARTS as u64, 2);
    let base = if can_move { 0 } else { FIXED_AT };
    put_part(&mut image, 0, INTERPRETER, READ, [0x200, base + 0x200, 28, 28]);
    put_part(&mut image, 1, LOADED, READ | EXECUTE, [0, base, 0x800, 0x800]);
    put_part(&mut image, 2, LOADED, READ | WRITE, [0x800, base + 0x2800, 0x700, 0x5000]);
    put_part(&mut image, 3, DYNAMIC, READ | WRITE, [0x900, base + 0x2900, 0x100, 0x100]);
    put_part(&mut image, 4, LOADED, READ, [0xF00, base + 0x9F00, 0x100, 0x100]);
    image[0x200..0x21B].copy_from_slice(b"/lib64/ld-linux-x86-64.so.2");
    image
}

fn fold_image(fold: &mut Fold, bytes: &[u8], file_size: u64) {
    let whole = Image::parse(bytes, file_size);
    let segments = whole.and_then(|image| image.segments(image.base(USUAL_BASE)).collect::<Result<Vec<_>, _>>());
    match (whole, &segments) {
        (Ok(image), Ok(segments)) => {
            fold.number(segments.len() as i64);
            fold.number(image.entry(0) as i64);
            fold.number(image.base(USUAL_BASE) as i64);
            for segment in segments {
                fold.number((segment.address - image.base(USUAL_BASE)) as i64);
                fold.number(segment.size as i64);
                fold.number(segment.offset as i64);
                fold.number(segment.size_in_file as i64);
                fold.number(segment.access);
            }
        }
        _ => fold.number(-1),
    }
    let known = Image::parse(bytes, bytes.len() as u64);
    let path = known.ok().and_then(|image| image.interpreter());
    fold.number(path.is_some());
    if let Some(path) = path {
        fold.bytes(&path[..path.len().min(63)]);
    }
    fold.number(known.map_or(0, |image| image.stored_size()) as i64);
}

#[test]
fn headers_are_judged_as_recorded() {
    let values = [0, 1, 2, 3, 0x38, 0x40, 0x7F, 0x80, 0xFF];
    let mut recording = Recording::open("elf");
    let mut random = Rng::new(48);
    for (can_move, name) in [(false, "fixed"), (true, "movable")] {
        let image = program(can_move);
        for round in 0..40 {
            let mut fold = Fold::default();
            for _ in 0..1000 {
                let mut changed = image.clone();
                for _ in 0..random.below(4) {
                    let at = random.below((HEADER + PARTS * PART_HEADER) as u32);
                    changed[at] = random.pick(&values);
                }
                let known = if random.below(4) != 0 { SIZE } else { random.below(SIZE as u32) };
                let size = if random.below(4) != 0 { SIZE } else { random.below(2 * SIZE as u32) };
                fold_image(&mut fold, &changed[..known], size as u64);
            }
            recording.check_fold(&std::format!("{name} {round}"), &mut fold);
        }
    }
    recording.finish();
}

#[test]
fn zero_pages_come_after_the_last_page_with_data() {
    let image = program(false);
    let segment = Image::parse(&image, SIZE as u64).unwrap().segments(0).nth(1).unwrap().unwrap();
    assert_eq!(segment.pages(), FIXED_AT + 0x2000..FIXED_AT + 0x8000);
    assert_eq!(segment.pages_with_data(), FIXED_AT + 0x2000..FIXED_AT + 0x3000);
    let empty = Segment { size_in_file: 0, ..segment };
    assert!(empty.pages_with_data().is_empty());
}

#[test]
fn only_base_relocations_inside_the_table_are_reported() {
    let mut image = program(true);
    for (at, value) in [(0x900, 7), (0x908, 0x2A00), (0x910, 8), (0x918, 60)] {
        put(&mut image, at, value, 8);
    }
    for (index, kind) in [(0, 8), (1, 6), (2, 8)] {
        let at = 0xA00 + index * 24;
        put(&mut image, at, 0x2B00 + index as u64 * 8, 8);
        put(&mut image, at + 8, kind, 8);
        put(&mut image, at + 16, 0x1234, 8);
    }
    let found = |image: &[u8]| Image::parse(image, SIZE as u64).unwrap().relocations(USUAL_BASE).collect::<Vec<_>>();
    assert_eq!(found(&image), [Relocation { address: USUAL_BASE + 0x2B00, value: USUAL_BASE + 0x1234 }]);
    put(&mut image, 0x918, u64::MAX, 8);
    let found = found(&image);
    assert_eq!(found.len(), 2);
    assert_eq!(found[1].address, USUAL_BASE + 0x2B10);
}

#[test]
fn damaged_headers_never_reach_outside() {
    let image = program(true);
    let look = |bytes: &[u8]| {
        let Ok(image) = Image::parse(bytes, bytes.len() as u64) else { return };
        image.relocations(USUAL_BASE).for_each(drop);
        for segment in image.segments(image.base(USUAL_BASE)).flatten() {
            assert!(segment.offset + segment.size_in_file <= bytes.len() as u64);
            assert!(segment.address >= PAGE && segment.address + segment.size <= END_OF_PROGRAMS);
            assert!(segment.pages_with_data().end <= segment.pages().end);
        }
    };
    (0..=SIZE).for_each(|len| look(&image[..len]));
    for at in 0..HEADER + PARTS * PART_HEADER {
        for value in 0..=u8::MAX {
            let mut changed = image.clone();
            changed[at] = value;
            look(&changed);
        }
    }
}

#[test]
fn shipped_programs_can_be_loaded() {
    let build = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../build");
    let files = std::fs::read_dir(build).into_iter().flatten().flatten().map(|entry| entry.path());
    let is_program = |path: &std::path::PathBuf| {
        path.extension().is_some_and(|end| end == "elf") && !path.to_string_lossy().contains("kernel")
    };
    for path in files.filter(is_program) {
        let bytes = std::fs::read(&path).unwrap();
        let image = Image::parse(&bytes, bytes.len() as u64).unwrap();
        let base = image.base(USUAL_BASE);
        let segments = image.segments(base).collect::<Result<Vec<_>, _>>().unwrap();
        assert!(segments.iter().any(|segment| segment.pages().contains(&image.entry(base))), "{}", path.display());
    }
}
