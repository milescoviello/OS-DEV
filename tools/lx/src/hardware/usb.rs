use std::fs::{File, read, read_dir, read_to_string};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::cards::ioctl;
use crate::linux::*;
use crate::report::Report;
use crate::waits::{POLL_OUT, state_of};

const CONTROL: u64 = 0xC018_5500;
const BULK: u64 = 0xC018_5502;
const DRIVER: u64 = 0x4104_5508;
const SUBMIT: u64 = 0x8038_550A;
const DISCARD: u64 = 0x550B;
const COLLECT_NOW: u64 = 0x4008_550D;
const CLAIM: u64 = 0x8004_550F;
const RELEASE: u64 = 0x8004_5510;

const ENODATA: i32 = 61;
const ETIMEDOUT: i32 = 110;
const OUTPUT: u8 = 0x02;
const INPUT: u8 = 0x81;

#[repr(C)]
struct Transfer {
    endpoint: u32,
    len: u32,
    most_ms: u32,
    data: *mut u8,
}

#[repr(C)]
struct ControlTransfer {
    setup: [u8; 8],
    most_ms: u32,
    data: *mut u8,
}

/// The kernel writes into it while the probe waits, so every look at it is volatile.
#[repr(C)]
struct Urb {
    kind: u8,
    endpoint: u8,
    status: i32,
    flags: u32,
    data: *mut u8,
    len: i32,
    moved: i32,
    rest: [i32; 4],
    mark: usize,
}

struct Adapter(File);

impl Adapter {
    fn ask<T>(&self, request: u64, value: *mut T) -> Result<i32, i32> {
        // SAFETY: each request gets the structure that belongs to it.
        result(unsafe { ioctl(self.0.as_raw_fd(), request, value.cast()) })
    }

    fn control(&self, setup: [u8; 8], data: &mut [u8]) -> Result<i32, i32> {
        let mut transfer = ControlTransfer { setup, most_ms: 1000, data: data.as_mut_ptr() };
        self.ask(CONTROL, &raw mut transfer)
    }

    fn bulk(&self, endpoint: u8, data: &mut [u8], most_ms: u32) -> Result<i32, i32> {
        let len = data.len() as u32;
        let mut transfer = Transfer { endpoint: endpoint.into(), len, most_ms, data: data.as_mut_ptr() };
        self.ask(BULK, &raw mut transfer)
    }

    fn on_interface(&self, request: u64, mut interface: i32) -> Result<i32, i32> {
        self.ask(request, &raw mut interface)
    }

    fn read_line(&self, len: usize) -> Vec<u8> {
        const PACKET: usize = 64;
        let (mut text, end) = (Vec::new(), Instant::now() + Duration::from_secs(5));
        while text.len() < len && Instant::now() < end {
            let mut bytes = [0; 8 * PACKET];
            let moved = self.bulk(INPUT, &mut bytes, 200).unwrap_or(0) as usize;
            bytes[..moved]
                .chunks(PACKET)
                .for_each(|packet| text.extend_from_slice(packet.get(2..).unwrap_or_default()));
        }
        text
    }
}

fn find() -> Option<(PathBuf, PathBuf)> {
    let is_it = |home: &PathBuf| {
        let text = |file: &str| read_to_string(home.join(file)).unwrap_or_default();
        (text("idVendor").trim_end(), text("idProduct").trim_end()) == ("0403", "6001")
    };
    let home = read_dir("/sys/bus/usb/devices").ok()?.filter_map(|entry| Some(entry.ok()?.path())).find(is_it)?;
    let number = |file: &str| read_to_string(home.join(file)).ok()?.trim_end().parse::<u32>().ok();
    let node = format!("/dev/bus/usb/{:03}/{:03}", number("busnum")?, number("devnum")?);
    Some((home, node.into()))
}

fn check_requests(report: &mut Report, adapter: &Adapter, described: &[u8]) {
    let mut device = [0; 18];
    let moved = adapter.control([0x80, 6, 0, 1, 0, 0, 18, 0], &mut device);
    report.check(moved == Ok(18) && device == described[..18], "the device describes itself as in /sys");
    let unknown = adapter.control([0x80, 6, 0, 0x77, 0, 0, 18, 0], &mut [0; 18]);
    report.check_eq(unknown, Err(EPIPE), "a request that the device refuses is EPIPE");
    let moved = adapter.control([0x80, 6, 0, 1, 0, 0, 18, 0], &mut device);
    report.check_eq(moved, Ok(18), "...and the next one works");
    let mut name = [0_u8; 260];
    report.check_eq(adapter.ask(DRIVER, name.as_mut_ptr()), Err(ENODATA), "no driver has the device");
    report.check_eq(adapter.bulk(0x0E, &mut [0; 4], 100), Err(ENOENT), "an endpoint that is not there");
    report.check_eq(adapter.bulk(OUTPUT, &mut [], 1000), Ok(0), "a transfer takes its interface by itself");
    report.check_eq(adapter.on_interface(RELEASE, 0), Ok(0), "...which can be given back");
}

fn check_claims(report: &mut Report, adapter: &Adapter, node: &PathBuf) {
    report.check_eq(adapter.on_interface(CLAIM, 9), Err(ENOENT), "an interface that is not there");
    report.check_eq(adapter.on_interface(CLAIM, 0), Ok(0), "a program takes the interface");
    let other = Adapter(File::options().read(true).write(true).open(node).expect("the device"));
    report.check_eq(other.on_interface(CLAIM, 0), Err(EBUSY), "...and nobody else gets it");
    report.check_eq(other.on_interface(RELEASE, 0), Err(EINVAL), "...or gives it back");
    drop(other);
    report.check_eq(adapter.bulk(OUTPUT, &mut [], 1000), Ok(0), "an empty transfer");
}

fn check_line(report: &mut Report, adapter: &Adapter) {
    const SET_SPEED_38400: [u8; 8] = [0x40, 3, 0x4E, 0, 0, 0, 0, 0];
    adapter.control(SET_SPEED_38400, &mut []).expect("the speed");
    adapter.read_line(0);
    let mut text = *b"over the line and back";
    report.check_eq(adapter.bulk(OUTPUT, &mut text, 1000), Ok(22), "a line is written");
    report.check_eq(adapter.read_line(22), b"over the line and back", "...and comes back");
    let mut long: Vec<u8> = (0..40_000).map(|at| (at % 123) as u8 | 0x80).collect();
    let sent = adapter.bulk(OUTPUT, &mut long, 5000);
    report.check_eq(sent, Ok(40_000), "40,000 bytes in one transfer, which the other end looks at");
}

fn check_queue(report: &mut Report, adapter: &Adapter) {
    const BULK_KIND: u8 = 3;
    let place = |bytes: &mut [u8], endpoint: u8, mark: usize| Urb {
        kind: BULK_KIND,
        endpoint,
        status: 1,
        flags: 0,
        data: bytes.as_mut_ptr(),
        len: bytes.len() as i32,
        moved: -1,
        rest: [0; 4],
        mark,
    };
    let (mut first, mut second, mut output) = ([0; 64], [0; 64], *b"queued");
    let mut urbs = [place(&mut first, INPUT, 1), place(&mut second, INPUT, 2)];
    let [one, two] = urbs.each_mut().map(std::ptr::from_mut);
    let collect = || {
        let mut done = std::ptr::null_mut::<Urb>();
        adapter.ask(COLLECT_NOW, &raw mut done)?;
        // SAFETY: the kernel gives back one of the pointers that it got.
        Ok((done, unsafe { (&raw const (*done).status).read_volatile() }))
    };
    while adapter.bulk(INPUT, &mut [0; 512], 50).is_ok_and(|moved| moved > 2) {}
    report.check_eq([adapter.ask(SUBMIT, one), adapter.ask(SUBMIT, two)], [Ok(0); 2], "two transfers wait in line");
    report.check_eq(adapter.ask(DISCARD, one), Ok(0), "the first is given up");
    report.check_eq(collect(), Ok((one, -ENOENT)), "...and comes back so");
    report.check_eq(adapter.ask(DISCARD, one), Err(EINVAL), "...once");
    adapter.bulk(OUTPUT, &mut output, 1000).expect("a line");
    let end = Instant::now() + Duration::from_secs(5);
    while state_of(adapter.0.as_raw_fd(), POLL_OUT, 100) & POLL_OUT == 0 && Instant::now() < end {}
    let done = collect();
    // SAFETY: the transfer is over.
    let moved = unsafe { (&raw const (*two).moved).read_volatile() };
    report.check(done == Ok((two, 0)) && moved >= 2, format_args!("the second goes on: {done:?}, {moved} bytes"));
    report.check_eq(collect(), Err(EAGAIN), "then nothing is left");
    let start = Instant::now();
    while adapter.bulk(INPUT, &mut [0; 512], 50).is_ok_and(|moved| moved > 2) {}
    let late = adapter.bulk(INPUT, &mut [0; 512], 100);
    report.check(matches!(late, Ok(2) | Err(ETIMEDOUT)), format_args!("silence ends in time: {late:?}"));
    report.check(start.elapsed() < Duration::from_secs(3), "...not much later");
}

pub fn lxusb(_: &[String]) -> i32 {
    let mut report = Report::new("LXUSB");
    let Some((home, node)) = find() else {
        report.say("needs a serial adapter that sends back the letters it gets");
        return 0;
    };
    let adapter = Adapter(File::options().read(true).write(true).open(&node).expect("the device"));
    let described = read(home.join("descriptors")).expect("descriptors");
    check_requests(&mut report, &adapter, &described);
    check_claims(&mut report, &adapter, &node);
    check_line(&mut report, &adapter);
    check_queue(&mut report, &adapter);
    drop(adapter);
    let again = Adapter(File::options().read(true).write(true).open(&node).expect("the device"));
    report.check_eq(again.on_interface(CLAIM, 0), Ok(0), "the end of a program gives everything back");
    sleep(Duration::from_millis(1));
    report.finish()
}
