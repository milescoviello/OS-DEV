use core::ffi::c_int;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use capi::export;
use disk::{Disk, SECTOR};

use super::ring::Part;
use super::{Device, Queue, READY};
use crate::lock::TaskLock;
use crate::log;
use crate::shared::Buffer;
use crate::storage::{MOST_AT_ONCE, check};

const ID: u16 = 0x1001;
const PARTS: u16 = 3;
const READ: u32 = 0;
const WRITE: u32 = 1;
const DONE: u8 = 0;
const NOT_ANSWERED: u8 = 0xFF;

const HEADER: usize = 16;
const ANSWER: usize = HEADER;
const DATA: usize = 512;
const RETRIES: usize = 3;
const MOST_REPORTS: u32 = 12;

struct Block {
    device: Device,
    queue: Queue,
    buffer: Buffer,
    sectors: u64,
}

static BLOCK: TaskLock<Option<Block>> = TaskLock::new(None);

impl Block {
    fn start() -> Option<Self> {
        let device = Device::find(ID)?;
        device.accept(0);
        let sectors = device.setting_u64(0);
        let queue = device.queue(0, PARTS)?;
        let block = Self { device, queue, buffer: Buffer::new(DATA + MOST_AT_ONCE * SECTOR)?, sectors };
        device.add_status(READY);
        Some(block)
    }

    /// Nothing means that the device does not answer any more.
    fn transfer(&mut self, kind: u32, first: u64, len: usize) -> Option<u8> {
        self.buffer.write(0, kind);
        self.buffer.write(4, 0u32);
        self.buffer.write(8, first);
        self.buffer.write(ANSWER, NOT_ANSWERED);
        let data = DATA..DATA + len;
        let data =
            if kind == WRITE { Part::to_device(&self.buffer, data) } else { Part::from_device(&self.buffer, data) };
        let parts =
            [Part::to_device(&self.buffer, 0..HEADER), data, Part::from_device(&self.buffer, ANSWER..ANSWER + 1)];
        self.queue.run(0, &parts)?;
        Some(self.buffer.read(ANSWER))
    }
}

fn run(kind: u32, first: u64, len: usize, before: impl Fn(&Buffer), after: impl FnOnce(&Buffer)) -> Option<()> {
    static REPORTS: AtomicU32 = AtomicU32::new(0);
    let mut place = BLOCK.lock();
    let block = place.as_mut()?;
    let end = first.checked_add((len / SECTOR) as u64)?;
    if len == 0 || len > MOST_AT_ONCE * SECTOR || block.sectors != 0 && end > block.sectors {
        return None;
    }
    let mut answer = None;
    for _ in 0..=RETRIES {
        before(&block.buffer);
        answer = block.transfer(kind, first, len);
        if answer.is_none_or(|answer| answer == DONE) {
            break;
        }
    }
    if answer == Some(DONE) {
        after(&block.buffer);
        return Some(());
    }
    if REPORTS.fetch_add(1, Relaxed) < MOST_REPORTS {
        log!(
            "[virtio-blk] request kind {kind} at {first} of {len} bytes failed: {answer:?} (None: timeout, now offline)"
        );
    }
    if answer.is_none() {
        block.device.stop();
        *place = None;
    }
    None
}

pub fn sectors() -> Option<u64> {
    BLOCK.lock().as_ref().map(|block| block.sectors)
}

pub fn read(first: u64, out: &mut [u8]) -> Option<()> {
    run(READ, first, out.len(), |_| {}, |buffer| buffer.copy_to(DATA, out))
}

pub fn write(first: u64, data: &[u8]) -> Option<()> {
    run(WRITE, first, data.len(), |buffer| buffer.copy_from(DATA, data), |_| {})
}

struct VirtioDisk;

impl Disk for VirtioDisk {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        read(first, out)
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        write(first, data)
    }
}

fn self_test() {
    let Some(sectors) = sectors() else {
        return log!("[virtio-blk] no virtio block device found (none attached; legacy ATA boot intact).\n");
    };
    log!("[ ok ] virtio-blk up: {sectors} sectors ({} MiB) via virtqueue (boot stays on legacy ATA).", sectors / 2048);
    check::compare_long_read("virtio-blk", &VirtioDisk, sectors);
    check::show_sectors("virtio-blk", &VirtioDisk);
    check::check_write("virtio-blk", &VirtioDisk, sectors);
    log!("[ ok ] virtio-blk read self-test complete (bytes above are the real disk content).\n");
}

export! {
    fn virtio_blk_init() -> c_int {
        let mut block = BLOCK.lock();
        if block.is_none() {
            *block = Block::start();
        }
        if block.is_some() { 0 } else { -1 }
    }
    fn virtio_blk_selftest() { self_test() }
}
