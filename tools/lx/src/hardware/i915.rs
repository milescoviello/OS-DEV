use std::fs::File;
use std::os::fd::{AsFd, AsRawFd};
use std::time::{Duration, Instant};

use super::cards::ioctl;
use crate::linux::*;
use crate::memory::PAGE;
use crate::report::Report;

const NODE: &str = "/dev/dri/renderD128";

const fn request<T>(number: u64) -> u64 {
    const BOTH_WAYS: u64 = 3;
    BOTH_WAYS << 30 | (size_of::<T>() as u64) << 16 | (b'd' as u64) << 8 | number
}

#[repr(C)]
struct Version {
    numbers: [i32; 4],
    texts: [[usize; 2]; 3],
}

#[repr(C)]
#[derive(Default)]
struct Create {
    size: u64,
    handle: u32,
    unused: u32,
}

#[repr(C)]
struct Move {
    handle: u32,
    unused: u32,
    offset: u64,
    size: u64,
    address: usize,
}

#[repr(C)]
struct Place {
    handle: u32,
    unused: u32,
    offset: u64,
    flags: u64,
    more: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Object {
    handle: u32,
    relocation_count: u32,
    relocations: usize,
    align: u64,
    offset: u64,
    flags: u64,
    more: [u64; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Relocation {
    target: u32,
    delta: u32,
    offset: u64,
    presumed: u64,
    domains: [u32; 2],
}

#[repr(C)]
#[derive(Default)]
struct Batch {
    objects: usize,
    object_count: u32,
    start: u32,
    len: u32,
    unused: [u32; 2],
    fence_count: u32,
    fences: u64,
    flags: u64,
    context: u64,
    descriptors: u64,
}

const RENDER: u64 = 1;
const NEEDS_NO_RELOCATIONS: u64 = 1 << 11;
const TARGETS_ARE_PLACES: u64 = 1 << 12;

const STORE: u32 = 0x20 << 23 | 2;
const GO_ON_AT: u32 = 0x31 << 23 | 1 << 8;
const END: u32 = 0x0A << 23;
const NOWHERE: u64 = u64::MAX;

struct Card(File);

struct Buffer {
    handle: u32,
    map: Map,
}

impl Card {
    fn ask<T>(&self, number: u64, value: &mut T) -> Result<i32, i32> {
        // SAFETY: each request gets the structure that belongs to it.
        result(unsafe { ioctl(self.0.as_raw_fd(), request::<T>(number), (&raw mut *value).cast()) })
    }

    fn driver(&self) -> String {
        let mut name = [0_u8; 32];
        let mut version = Version { numbers: [0; 4], texts: [[name.len(), name.as_mut_ptr().addr()], [0; 2], [0; 2]] };
        self.ask(0x00, &mut version).expect("DRM_IOCTL_VERSION");
        let name = std::hint::black_box(name);
        String::from_utf8_lossy(&name[..version.texts[0][0].min(name.len())]).into_owned()
    }

    fn buffer(&self, size: usize) -> Buffer {
        const WRITTEN_BACK: u64 = 2;
        let mut create = Create { size: size as u64, ..Create::default() };
        self.ask(0x5B, &mut create).expect("a buffer");
        let mut place = Place { handle: create.handle, unused: 0, offset: 0, flags: WRITTEN_BACK, more: 0 };
        self.ask(0x64, &mut place).expect("a place for its mapping");
        let map = Map::new(size, READ | WRITE, SHARED, Some((self.0.as_fd(), place.offset as usize)));
        Buffer { handle: create.handle, map: map.expect("a mapping") }
    }

    fn context(&self) -> u64 {
        let mut context = [0_u32; 2];
        self.ask(0x6D, &mut context).expect("a context");
        context[0].into()
    }

    fn close(&self, buffer: Buffer) {
        self.ask_to_close(buffer.handle).expect("DRM_IOCTL_GEM_CLOSE");
    }

    fn ask_to_close(&self, handle: u32) -> Result<i32, i32> {
        const CLOSE: u64 = 0x4008_6409;
        let mut close = [handle, 0];
        // SAFETY: the request gets the structure that belongs to it.
        result(unsafe { ioctl(self.0.as_raw_fd(), CLOSE, (&raw mut close).cast()) })
    }

    fn run(&self, objects: &mut [Object], context: u64, flags: u64) -> Result<i32, i32> {
        let mut batch = Batch {
            objects: objects.as_mut_ptr().addr(),
            object_count: objects.len() as u32,
            len: 64,
            flags: RENDER | TARGETS_ARE_PLACES | flags,
            context,
            ..Batch::default()
        };
        self.ask(0x69, &mut batch)
    }

    /// The batch and what it writes to are buffers of their own, as they are for every program that draws.
    fn store(&self, to: &Buffer, batch: &Buffer, context: u64, value: u32) -> Result<[u64; 2], i32> {
        const AT: u64 = 8;
        const DELTA: u32 = 16;
        [STORE, 0, 0, value, END, 0].iter().enumerate().for_each(|(at, &word)| batch.map.set(at * 4, word));
        let relocation = [Relocation { target: 0, delta: DELTA, offset: AT, presumed: NOWHERE, domains: [0; 2] }];
        let mut objects = [
            Object { handle: to.handle, ..Object::default() },
            Object {
                handle: batch.handle,
                relocation_count: 1,
                relocations: relocation.as_ptr().addr(),
                ..Object::default()
            },
        ];
        self.run(&mut objects, context, 0)?;
        let told = std::hint::black_box(relocation)[0].presumed;
        let is_relocated = u64::from(batch.map.get::<u32>(AT as usize)) == told + u64::from(DELTA);
        if is_relocated && told == objects[0].offset { Ok(objects.map(|object| object.offset)) } else { Err(0) }
    }
}

fn stored(buffer: &Buffer) -> u32 {
    buffer.map.get(16)
}

fn check_memory(report: &mut Report, card: &Card) {
    let buffer = card.buffer(2 * PAGE);
    let data = [0x5A_u8; 100];
    let mut back = [0_u8; 100];
    let offset = PAGE as u64 - 50;
    let copy = |address| Move { handle: buffer.handle, unused: 0, offset, size: 100, address };
    let done = [
        card.ask(0x5D, &mut copy(data.as_ptr().addr())),
        card.ask(0x5C, &mut copy(back.as_mut_ptr().addr())),
        card.ask(0x5D, &mut Move { offset: 2 * PAGE as u64 - 50, ..copy(data.as_ptr().addr()) }),
    ];
    let is_same = std::hint::black_box(back) == data && buffer.map.get::<u8>(PAGE + 49) == 0x5A;
    report
        .check(is_same && done == [Ok(0), Ok(0), Err(EINVAL)], "a buffer is written, read and mapped, and has an end");
    card.close(buffer);
}

fn check_batches(report: &mut Report, card: &Card) {
    let (data, batch) = (card.buffer(PAGE), card.buffer(PAGE));
    let first = card.store(&data, &batch, 0, 0xCAFE);
    report.check(first.is_ok() && stored(&data) == 0xCAFE, "a batch stores a number where a relocation says");
    let offsets = first.unwrap_or_default();
    batch.map.set(12, 0xF00D_u32);
    let mut objects = [(&data, offsets[0]), (&batch, offsets[1])].map(|(buffer, offset)| Object {
        handle: buffer.handle,
        offset,
        ..Object::default()
    });
    let again = card.run(&mut objects, 0, NEEDS_NO_RELOCATIONS);
    report.check(again == Ok(0) && stored(&data) == 0xF00D, "...and again without one, as nothing has moved");
    let contexts = [card.context(), card.context()];
    let is_right = (1..=20).all(|turn| {
        let context = contexts[turn as usize % 2];
        card.store(&data, &batch, context, turn).is_ok() && stored(&data) == turn
    });
    report.check(is_right, "...in two contexts in turn");
    [data, batch].into_iter().for_each(|buffer| card.close(buffer));
}

/// Each step needs addresses that no batch has used before, for the batch itself as well.
fn check_new_addresses(report: &mut Report, card: &Card) {
    const STEPS: u32 = 24;
    const SIZE: usize = 3 << 20;
    let context = card.context();
    let mut buffers = Vec::new();
    let is_right = (1..=STEPS).all(|step| {
        let (data, batch) = (card.buffer(SIZE), card.buffer(SIZE));
        let is_right = card.store(&data, &batch, context, step).is_ok() && stored(&data) == step;
        buffers.extend([data, batch]);
        is_right
    });
    report.check(
        is_right,
        format_args!("{} MB of buffers get addresses one after the other", (buffers.len() * SIZE) >> 20),
    );
    buffers.into_iter().for_each(|buffer| card.close(buffer));
}

fn check_endless(report: &mut Report, card: &Card) {
    const EIO: i32 = 5;
    let endless = card.buffer(PAGE);
    [GO_ON_AT, 0].iter().enumerate().for_each(|(at, &word)| endless.map.set(at * 4, word));
    let relocation = [Relocation { target: 0, delta: 0, offset: 4, presumed: NOWHERE, domains: [0; 2] }];
    let mut objects = [Object {
        handle: endless.handle,
        relocation_count: 1,
        relocations: relocation.as_ptr().addr(),
        ..Object::default()
    }];
    let start = Instant::now();
    let ending = card.run(&mut objects, 0, 0);
    let spent = start.elapsed();
    report.check(
        ending == Err(EIO) && spent < Duration::from_secs(10),
        format_args!("a batch without an end is stopped after {spent:.1?}"),
    );
    let (data, batch) = (card.buffer(PAGE), card.buffer(PAGE));
    let is_right = card.store(&data, &batch, 0, 7).is_ok() && stored(&data) == 7;
    report.check(is_right, "...and the next one runs");
}

fn check_refusals(report: &mut Report, card: &Card) {
    let data = card.buffer(PAGE);
    let unknown = card.run(&mut [Object { handle: 9999, ..Object::default() }], 0, 0);
    let other_engine = card.run(&mut [Object { handle: data.handle, ..Object::default() }], 0, 2);
    let no_context = card.run(&mut [Object { handle: data.handle, ..Object::default() }], 99, 0);
    report.check_eq(
        [unknown, other_engine, no_context],
        [Err(ENOENT), Err(EINVAL), Err(ENOENT)],
        "what is not there is refused",
    );
}

pub fn lxi915(_: &[String]) -> i32 {
    let mut report = Report::new("LXI915");
    let card = File::options().read(true).write(true).open(NODE).ok().map(Card);
    let Some(card) = card.filter(|card| card.driver() == "i915") else {
        report.say("needs a graphics processor with the driver i915");
        return 0;
    };
    check_memory(&mut report, &card);
    check_batches(&mut report, &card);
    check_new_addresses(&mut report, &card);
    check_refusals(&mut report, &card);
    check_endless(&mut report, &card);
    report.finish()
}
