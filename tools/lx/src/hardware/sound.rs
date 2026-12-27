use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::time::Instant;

use super::cards::ioctl;
use crate::linux::{EBUSY, result};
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
    let error = open().err().and_then(|error| error.raw_os_error());
    report.check_eq(error, Some(EBUSY), "a second program has to wait for its turn");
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
    report.check(open().is_ok(), "then it is free again");
    report.finish()
}
