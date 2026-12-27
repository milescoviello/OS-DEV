use std::fs::File;
use std::io::{Read, Write, pipe};
use std::os::fd::AsRawFd;

use crate::linux::*;
use crate::report::Report;
use crate::waits::{raw_call, syscall};

const FROM: &str = "/tmp/lxsplice.from";
const TO: &str = "/tmp/lxsplice.to";
const DOES_NOT_WAIT: u32 = 2;

fn splice(from: &impl AsRawFd, start: Option<&mut i64>, to: &impl AsRawFd, len: usize, flags: u32) -> Result<i64, i32> {
    const SPLICE: i64 = 275;
    let start = start.map_or(std::ptr::null_mut(), std::ptr::from_mut);
    let end = std::ptr::null_mut::<i64>();
    // SAFETY: the kernel only touches the offset.
    let moved = unsafe { syscall(SPLICE, from.as_raw_fd(), start, to.as_raw_fd(), end, len, flags) };
    if moved < 0 { Err(last_error()) } else { Ok(moved) }
}

pub fn lxsplice(_: &[String]) -> i32 {
    const TEE: i64 = 276;
    let mut report = Report::new("LXSPLICE");
    std::fs::write(FROM, "0123456789").expect(FROM);
    let from = File::open(FROM).expect(FROM);
    let (mut reader, mut writer) = pipe().expect("a pipe");
    let mut start = 3;
    let moved = splice(&from, Some(&mut start), &writer, 4, 0);
    report.check_eq((moved, start), (Ok(4), 7), "splice reads a file into a pipe from an offset, and moves it");
    let (mut second, copy) = pipe().expect("a pipe");
    let copied = raw_call(TEE, [reader.as_raw_fd() as usize, copy.as_raw_fd() as usize, 100, 0]);
    let mut bytes = [0; 4];
    second.read_exact(&mut bytes).expect("four bytes");
    report.check_eq((copied, &bytes), (Ok(4), b"3456"), "tee copies what is in a pipe");
    let to = File::create(TO).expect(TO);
    report.check_eq(splice(&reader, None, &to, 100, 0), Ok(4), "...which stays there for splice");
    report.check_eq(std::fs::read(TO).ok().as_deref(), Some(&b"3456"[..]), "...to a file");
    report.check_eq(splice(&reader, None, &to, 100, DOES_NOT_WAIT), Err(EAGAIN), "an empty pipe gives nothing");
    report.check_eq(splice(&from, None, &to, 100, 0), Err(EINVAL), "one of the two has to be a pipe");
    writer.write_all(b"last").expect("four bytes");
    report.check_eq(splice(&reader, None, &copy, 100, 0), Ok(4), "splice moves between pipes");
    second.read_exact(&mut bytes).expect("four bytes");
    drop(writer);
    let null = File::options().write(true).open("/dev/null").expect("/dev/null");
    report.check_eq((&bytes, splice(&reader, None, &null, 100, 0)), (b"last", Ok(0)), "without a writer it ends");
    report.check_eq(reader.read(&mut [0; 1]).ok(), Some(0), "...for a reader too");
    [FROM, TO].into_iter().for_each(|path| std::fs::remove_file(path).expect(path));
    report.finish()
}
