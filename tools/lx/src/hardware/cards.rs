use std::fs::File;
use std::os::fd::{AsFd, AsRawFd};

use crate::linux::Ending::Signal;
use crate::linux::*;
use crate::report::Report;
use crate::signals::SEGV;

const NODE: &str = "/dev/dri/renderD128";

unsafe extern "C" {
    fn ioctl(file: i32, request: u64, argument: *mut u8) -> i32;
}

/// The number of a request says how many bytes go in and out.
fn ask<const LEN: usize>(card: &File, number: u64, words: &mut [u32; LEN]) -> Result<i32, i32> {
    const BOTH_WAYS: u64 = 3;
    let request = BOTH_WAYS << 30 | (LEN as u64 * 4) << 16 | u64::from(b'd') << 8 | number;
    // SAFETY: the kernel reads and writes as many bytes as the request says.
    result(unsafe { ioctl(card.as_raw_fd(), request, words.as_mut_ptr().cast()) })
}

fn halves<T>(place: *mut T) -> [u32; 2] {
    let address = place.addr() as u64;
    [address as u32, (address >> 32) as u32]
}

fn name(card: &File) -> Result<(String, [u32; 3]), i32> {
    let mut text = [0_u8; 32];
    let place = halves(text.as_mut_ptr());
    let mut words = [0, 0, 0, 0, 32, 0, place[0], place[1], 0, 0, 0, 0, 0, 0, 0, 0];
    ask(card, 0x00, &mut words)?;
    let len = (words[4] as usize).min(text.len());
    Ok((String::from_utf8_lossy(&text[..len]).into_owned(), [words[0], words[1], words[2]]))
}

fn number(card: &File, request: u64, which: u32) -> Result<u64, i32> {
    let mut value = 0_u64;
    let place = halves(&raw mut value);
    ask(card, request, &mut [which, 0, place[0], place[1]]).map(|_| value)
}

const SIDE: u32 = 64;
const LEN: usize = (SIDE * SIDE * 4) as usize;

fn check_buffer(report: &mut Report, card: &File) {
    let [create, map, from_card, to_card, wait]: [u64; 5] = [0x44, 0x41, 0x46, 0x47, 0x48];
    let pattern = |at: usize| (at * 7 + 13) as u8;
    let mut words = [2, 1, 2, SIDE, SIDE, 1, 1, 0, 0, 0, 0, 0, LEN as u32, SIDE * 4];
    report.check_eq(ask(card, create, &mut words), Ok(0), "a buffer of 64 by 64 dots");
    let handle = words[10];
    let mut place = [0, 0, handle, 0];
    report.check_eq(ask(card, map, &mut place), Ok(0), "...has a place to map it");
    let offset = place[0] as usize | (place[1] as usize) << 32;
    let area = Map::new(LEN, READ | WRITE, SHARED, Some((card.as_fd(), offset))).expect("the buffer in memory");
    area.fill_with(pattern);
    let transfer = || [handle, 0, 0, 0, SIDE, SIDE, 1, 0, 0, SIDE * 4, 0];
    report.check_eq(ask(card, to_card, &mut transfer()), Ok(0), "its bytes go to the card");
    area.fill(0);
    report.check_eq(ask(card, from_card, &mut transfer()), Ok(0), "...and come back");
    report.check_eq(ask(card, wait, &mut [handle, 0]), Ok(0), "...once the card is done");
    report.check_eq(area.first_wrong(pattern), None, "they are the same");
    drop(area);
    let around = Map::anonymous(2 * LEN);
    let fixed = Map::at(around.address(), LEN, READ, SHARED | FIXED, Some((card.as_fd(), offset))).expect("MAP_FIXED");
    let found = (fixed.address(), fixed.get::<u8>(1));
    report.check_eq(found, (around.address(), pattern(1)), "the buffer goes to a fixed address");
    let writer = in_child(|| {
        fixed.set(0, 1_u8);
        0
    });
    report.check_eq(writer.wait(), Signal(SEGV), "a write to its read-only mapping ends the program");
    const CLOSE: u64 = 0x09;
    let request = 1 << 30 | 8 << 16 | u64::from(b'd') << 8 | CLOSE;
    // SAFETY: the kernel reads eight bytes.
    let answer = result(unsafe { ioctl(card.as_raw_fd(), request, [handle, 0].as_mut_ptr().cast()) });
    report.check_eq(answer, Ok(0), "the buffer is given back");
}

pub fn lxdrm(_: &[String]) -> i32 {
    const GET_NUMBER: u64 = 0x43;
    const HAS_3D: u32 = 1;
    const ABILITIES: u64 = 0x49;
    const ABILITY_BYTES: usize = 1384;
    let mut report = Report::new("LXDRM");
    let card = File::options().read(true).write(true).open(NODE).expect(NODE);
    report.check(name(&card).is_ok_and(|(name, _)| name == "virtio_gpu"), "the driver is virtio_gpu");
    report.check(number(&card, GET_NUMBER, HAS_3D).is_ok_and(|value| value != 0), "the card draws in 3D");
    let mut abilities = [0_u32; ABILITY_BYTES / 4];
    let place = halves(abilities.as_mut_ptr());
    let answer = ask(&card, ABILITIES, &mut [2, 2, place[0], place[1], ABILITY_BYTES as u32, 0]);
    report.check(answer == Ok(0) && abilities.iter().any(|&word| word != 0), "it says what it can draw");
    check_buffer(&mut report, &card);
    report.finish()
}

pub fn lxnvdrm(_: &[String]) -> i32 {
    const GET_NUMBER: u64 = 0x40;
    const OBJECTS: u64 = 0x47;
    let [vendor, memory_number, chip_number]: [u64; 3] = [3, 8, 11];
    const OF_DEVICE: u32 = 0xFF << 16;
    let mut report = Report::new("LXNVDRM");
    let card = File::options().read(true).write(true).open(NODE).expect(NODE);
    let (name, version) = name(&card).expect("DRM_IOCTL_VERSION");
    report.check(name == "nouveau" && version >= [1, 3, 1], format_args!("the driver is {name} {version:?}"));
    let mut new = [2 << 8, OF_DEVICE, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x80, u32::MAX, u32::MAX];
    report.check_eq(ask(&card, OBJECTS, &mut new), Ok(0), "a device object is made");
    let mut about = [0; 34];
    (about[0], about[1]) = (4 << 8, OF_DEVICE);
    report.check_eq(ask(&card, OBJECTS, &mut about), Ok(0), "...and says what it is");
    let (chip, memory) = (about[8] >> 16, u64::from(about[10]) | u64::from(about[11]) << 32);
    let get = |which: u64| {
        let mut words = [which as u32, 0, 0, 0];
        ask(&card, GET_NUMBER, &mut words).map(|_| u64::from(words[2]) | u64::from(words[3]) << 32)
    };
    report.check_eq(
        [get(vendor), get(chip_number)],
        [Ok(0x10DE), Ok(chip.into())],
        format_args!("chip {chip:03x} of NVIDIA"),
    );
    let is_right = get(memory_number) == Ok(memory) && memory >= 512 << 20;
    report.check(is_right, format_args!("it has {} MiB of memory", memory >> 20));
    report.finish()
}
