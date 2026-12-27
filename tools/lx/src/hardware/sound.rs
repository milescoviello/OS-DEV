use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::time::Instant;

use super::cards::ioctl;
use crate::linux::{EBUSY, Map, READ, SHARED, WRITE, result};
use crate::report::Report;

const OUTPUT: &str = "/dev/dsp";
const SPEED: u64 = 0xC004_5002;
const FORMAT: u64 = 0xC004_5005;
const CHANNELS: u64 = 0xC004_5006;
const PARTS: u64 = 0xC004_500A;
const FINISH: u64 = 0x5001;

fn ask(output: &File, request: u64, mut value: i32) -> Result<i32, i32> {
    // SAFETY: these requests read and write one number.
    result(unsafe { ioctl(output.as_raw_fd(), request, (&raw mut value).cast()) }).map(|_| value)
}

fn open() -> std::io::Result<File> {
    File::options().write(true).open(OUTPUT)
}

fn check_recording(report: &mut Report, mut input: File) {
    const FRAMES: usize = 24_000;
    let mut sound = vec![0; FRAMES * 4];
    let start = Instant::now();
    report.check(input.read_exact(&mut sound).is_ok(), "half a second of recording");
    let ms = start.elapsed().as_millis();
    report.check((400..800).contains(&ms), format_args!("...takes {ms} ms"));
    let error = File::open(OUTPUT).err().and_then(|error| error.raw_os_error());
    report.check_eq(error, Some(EBUSY), "a second program cannot record");
}

fn number(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"))
}

fn ask_alsa(device: &File, request: u64, record: &mut [u8]) -> Result<i32, i32> {
    // SAFETY: each record has the size that is part of its request.
    result(unsafe { ioctl(device.as_raw_fd(), request, record.as_mut_ptr().cast()) })
}

/// Silence, so that the recording of the test holds nothing but the tone.
fn check_alsa(report: &mut Report) {
    const REFINE: u64 = 0xC260_4110;
    const SET_UP: u64 = 0xC260_4111;
    const DRAIN: u64 = 0x4144;
    const WRITE_FRAMES: u64 = 0x4018_4150;
    const DROP: u64 = 0x4143;
    const EXCHANGE_POINTERS: u64 = 0xC088_4123;
    const RATE: usize = 260 + 3 * 12;
    const BUFFER_SIZE: usize = 260 + 9 * 12;
    const FRAMES: usize = 24_000;
    let device = File::options().read(true).write(true).open("/dev/snd/pcmC0D0p").expect("/dev/snd/pcmC0D0p");
    let mut wishes = vec![0u8; 608];
    wishes[4..260].fill(0xFF);
    (0..12).for_each(|at| wishes[264 + at * 12..268 + at * 12].fill(0xFF));
    report.check_eq(ask_alsa(&device, REFINE, &mut wishes), Ok(0), "ALSA says what it can do");
    report.check_eq([number(&wishes, RATE), number(&wishes, RATE + 4)], [48_000; 2], "...at one speed");
    [0, 4].iter().for_each(|end| wishes[BUFFER_SIZE + end..][..4].copy_from_slice(&4096u32.to_le_bytes()));
    report.check_eq(ask_alsa(&device, SET_UP, &mut wishes), Ok(0), "a program chooses a buffer");
    let map = Map::new(4096 * 4, READ | WRITE, SHARED, Some((device.as_fd(), 0)));
    report.check(map.is_ok_and(|map| map.holds(0)), "...and maps it");
    let silence = vec![[0i16; 2]; FRAMES];
    let mut order = [0, silence.as_ptr().addr() as u64, FRAMES as u64];
    let start = Instant::now();
    // SAFETY: the kernel reads as many frames as there are.
    let written = result(unsafe { ioctl(device.as_raw_fd(), WRITE_FRAMES, order.as_mut_ptr().cast()) });
    report.check_eq((written, order[0]), (Ok(0), FRAMES as u64), "half a second goes through it");
    // SAFETY: no argument.
    let drained = result(unsafe { ioctl(device.as_raw_fd(), DRAIN, std::ptr::null_mut()) });
    let ms = start.elapsed().as_millis();
    report.check(drained == Ok(0) && (300..900).contains(&ms), format_args!("...in {ms} ms"));
    let mut pointers = [0u8; 136];
    pointers[0] = 6;
    report.check_eq(ask_alsa(&device, EXCHANGE_POINTERS, &mut pointers), Ok(0), "the pointers can be read");
    report.check_eq([number(&pointers, 16), number(&pointers, 72)], [FRAMES as u32; 2], "...and both are at the end");
    // SAFETY: no argument.
    let dropped = result(unsafe { ioctl(device.as_raw_fd(), DROP, std::ptr::null_mut()) });
    report.check_eq(dropped, Ok(0), "it can be stopped");
}

/// One side is half as loud, so that a recording can be told from noise.
pub fn lxsound(_: &[String]) -> i32 {
    const SAMPLES_PER_SECOND: i32 = 48_000;
    const PERIOD: i32 = 96;
    const LOUDEST: i32 = 12_000;
    let mut report = Report::new("LXSOUND");
    let mut output = match open() {
        Ok(output) => output,
        Err(error) => {
            report.fail(format_args!("{OUTPUT}: {error}"));
            return report.finish();
        }
    };
    report.check(open().is_ok(), "a second program can play at the same time");
    report.check_eq(ask(&output, PARTS, 32 << 16 | 15), Ok(5 << 16 | 15), "only as many parts as fit into a second");
    report.check_eq(ask(&output, PARTS, 4 << 16 | 12), Ok(4 << 16 | 12), "four parts of 4 KiB");
    report.check_eq(ask(&output, FORMAT, 0x10), Ok(0x10), "samples have 16 bits");
    report.check_eq(ask(&output, CHANNELS, 2), Ok(2), "two sides");
    report.check_eq(ask(&output, SPEED, 44_100), Ok(SAMPLES_PER_SECOND), "it says the speed that it has");
    let height = |at: i32| {
        let at = at % PERIOD;
        (if at < PERIOD / 2 { at } else { PERIOD - at }) * 4 * LOUDEST / PERIOD - LOUDEST
    };
    let tone = (0..SAMPLES_PER_SECOND).flat_map(|at| [height(at), height(at) / 2]);
    let bytes: Vec<u8> = tone.flat_map(|sample| (sample as i16).to_le_bytes()).collect();
    if let Ok(input) = File::open(OUTPUT) {
        check_recording(&mut report, input);
    }
    let start = Instant::now();
    report.check(output.write_all(&bytes).is_ok(), "a second of sound");
    report.check(ask(&output, FINISH, 0).is_ok(), "...plays to its end");
    let ms = start.elapsed().as_millis();
    report.check((800..1300).contains(&ms), format_args!("...in {ms} ms"));
    drop(output);
    check_alsa(&mut report);
    report.finish()
}
