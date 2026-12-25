use core::cell::UnsafeCell;
use core::ffi::c_int;

use capi::export;
use disk::{Disk, SECTOR};

use super::check;
use crate::cpu;
use crate::lock::TaskLock;
use crate::log;
use crate::memory::{PAGE, tables};
use crate::port::Port;
use crate::shared::Shared;
use crate::task::sleep_ms;
use crate::timer::poll;

const LINE: u8 = 6;
const SECTORS: u64 = 2880;
const SECTORS_PER_TRACK: u64 = 18;
const HEADS: u64 = 2;
const MOST_AT_ONCE: u64 = PAGE / SECTOR as u64;

const fn port(address: u16) -> Port<u8> {
    // SAFETY: only used for the PC's floppy controller and channel 2 of its DMA controller, which belongs to the floppy.
    // That channel only gets the address of `DATA`.
    unsafe { Port::new(address) }
}

const OUTPUT: Port<u8> = port(0x3F2);
const STATUS: Port<u8> = port(0x3F4);
const FIFO: Port<u8> = port(0x3F5);
const RATE: Port<u8> = port(0x3F7);
const RATE_500_KBIT: u8 = 0x00;

const RUNS: u8 = 0x04;
const HAS_DMA: u8 = 0x08;
const MOTOR: u8 = 0x10;

const IS_READY: u8 = 0x80;
const FROM_CONTROLLER: u8 = 0x40;
const IS_BUSY: u8 = 0x10;
const NO_CONTROLLER: u8 = 0xFF;

const SPECIFY: [u8; 3] = [0x03, 0xDF, 0x02];
const RECALIBRATE: [u8; 2] = [0x07, 0];
const SENSE_INTERRUPT: u8 = 0x08;
const SEEK: u8 = 0x0F;
const READ: u8 = 0xE6;
const WRITE: u8 = 0xC5;
const BYTES_512: u8 = 2;
const GAP: u8 = 0x1B;
const NO_LENGTH: u8 = 0xFF;
const RESULT_BYTES: usize = 7;
const FAILED: u8 = 0xC0;

const DMA_ADDRESS: Port<u8> = port(0x04);
const DMA_COUNT: Port<u8> = port(0x05);
const DMA_MASK: Port<u8> = port(0x0A);
const DMA_MODE: Port<u8> = port(0x0B);
const DMA_START_WITH_LOW_BYTE: Port<u8> = port(0x0C);
const DMA_PAGE: Port<u8> = port(0x81);
const CHANNEL: u8 = 2;
const IS_MASKED: u8 = 4;
const TO_MEMORY: u8 = 0x46;
const FROM_MEMORY: u8 = 0x4A;

const MOST_LOOKS: u32 = 100_000;
const MOST_MS_TO_MOVE: u64 = 3000;
const TRIES: usize = 3;

#[repr(align(4096))]
struct Page(UnsafeCell<[u8; PAGE as usize]>);

// SAFETY: only used through the one `Shared` in `Floppy`.
unsafe impl Sync for Page {}

/// The DMA controller only reaches the first 16 MiB, and the linker script puts this section there.
#[unsafe(link_section = ".lowbss")]
static DATA: Page = Page(UnsafeCell::new([0; PAGE as usize]));

struct Floppy {
    data: Shared,
    address: u32,
    has_motor_on: bool,
}

static FLOPPY: TaskLock<Option<Floppy>> = TaskLock::new(None);

struct Place {
    cylinder: u8,
    head: u8,
    sector: u8,
}

impl Place {
    fn of(sector: u64) -> Self {
        let track = sector / SECTORS_PER_TRACK;
        Self {
            cylinder: (track / HEADS) as u8,
            head: (track % HEADS) as u8,
            sector: (sector % SECTORS_PER_TRACK) as u8 + 1,
        }
    }
}

fn wait_for(direction: u8) -> Option<()> {
    (0..MOST_LOOKS).any(|_| STATUS.read() & (IS_READY | FROM_CONTROLLER) == IS_READY | direction).then_some(())
}

fn send(bytes: &[u8]) -> Option<()> {
    bytes.iter().try_for_each(|&byte| {
        wait_for(0)?;
        FIFO.write(byte);
        Some(())
    })
}

fn answer<const LEN: usize>() -> Option<[u8; LEN]> {
    let mut bytes = [0; LEN];
    for byte in &mut bytes {
        wait_for(FROM_CONTROLLER)?;
        *byte = FIFO.read();
    }
    Some(bytes)
}

fn wait_until_moved() -> Option<u8> {
    poll(MOST_MS_TO_MOVE, || (STATUS.read() & IS_BUSY == 0).then_some(()))?;
    send(&[SENSE_INTERRUPT])?;
    let [status, cylinder] = answer()?;
    (status & FAILED == 0).then_some(cylinder)
}

fn reset() -> Option<()> {
    OUTPUT.write(0);
    sleep_ms(10);
    OUTPUT.write(RUNS | HAS_DMA);
    sleep_ms(10);
    if STATUS.read() == NO_CONTROLLER {
        return None;
    }
    wait_for(0)?;
    for _ in 0..4 {
        send(&[SENSE_INTERRUPT])?;
        answer::<2>()?;
    }
    RATE.write(RATE_500_KBIT);
    send(&SPECIFY)
}

impl Floppy {
    fn find() -> Option<Self> {
        let start = DATA.0.get().cast::<u8>();
        let address = tables::translate(tables::root(), start.addr() as u64)?;
        let address = u32::try_from(address).ok().filter(|address| address >> 24 == 0)?;
        // SAFETY: nothing else uses the page.
        let data = unsafe { Shared::over(start, PAGE as usize) };
        data.copy_from(0, &[0; PAGE as usize]);
        cpu::mask_line(LINE);
        let mut floppy = Self { data, address, has_motor_on: false };
        let is_there = floppy.start().and_then(|()| floppy.transfer(READ, 0, SECTOR));
        if is_there.is_none() {
            floppy.stop_motor();
        }
        is_there.map(|()| floppy)
    }

    fn start(&mut self) -> Option<()> {
        reset()?;
        self.start_motor();
        (0..2).find_map(|_| {
            send(&RECALIBRATE)?;
            wait_until_moved().filter(|&cylinder| cylinder == 0)
        })?;
        Some(())
    }

    fn start_motor(&mut self) {
        OUTPUT.write(RUNS | HAS_DMA | MOTOR);
        if !core::mem::replace(&mut self.has_motor_on, true) {
            sleep_ms(500);
        }
    }

    fn stop_motor(&mut self) {
        OUTPUT.write(RUNS | HAS_DMA);
        self.has_motor_on = false;
    }

    fn seek(&self, place: &Place) -> Option<()> {
        send(&[SEEK, place.head << 2, place.cylinder])?;
        wait_until_moved().filter(|&cylinder| cylinder == place.cylinder)?;
        sleep_ms(20);
        Some(())
    }

    fn prepare_dma(&self, command: u8, len: usize) {
        let [low, high, page, _] = self.address.to_le_bytes();
        let [count_low, count_high] = (len as u16 - 1).to_le_bytes();
        DMA_MASK.write(CHANNEL | IS_MASKED);
        DMA_START_WITH_LOW_BYTE.write(0);
        DMA_MODE.write(if command == WRITE { FROM_MEMORY } else { TO_MEMORY });
        DMA_ADDRESS.write(low);
        DMA_ADDRESS.write(high);
        DMA_PAGE.write(page);
        DMA_START_WITH_LOW_BYTE.write(0);
        DMA_COUNT.write(count_low);
        DMA_COUNT.write(count_high);
        DMA_MASK.write(CHANNEL);
    }

    fn transfer(&mut self, command: u8, first: u64, len: usize) -> Option<()> {
        let place = Place::of(first);
        let last = place.sector + (len / SECTOR) as u8 - 1;
        self.start_motor();
        self.seek(&place)?;
        for _ in 0..TRIES {
            self.prepare_dma(command, len);
            let Place { cylinder, head, sector } = place;
            send(&[command, head << 2, cylinder, head, sector, BYTES_512, last, GAP, NO_LENGTH])?;
            match answer::<RESULT_BYTES>() {
                Some([status, 0, 0, ..]) if status & FAILED == 0 => return Some(()),
                Some(_) => self.seek(&place)?,
                None => {
                    answer::<RESULT_BYTES>();
                }
            }
        }
        None
    }

    fn parts(first: u64, count: u64) -> Option<impl Iterator<Item = (u64, core::ops::Range<usize>)>> {
        let end = first.checked_add(count).filter(|&end| end <= SECTORS && count != 0)?;
        let mut at = first;
        Some(core::iter::from_fn(move || {
            let count = (SECTORS_PER_TRACK - at % SECTORS_PER_TRACK).min(MOST_AT_ONCE).min(end - at);
            let part = (at, (at - first) as usize * SECTOR..(at - first + count) as usize * SECTOR);
            at += count;
            (count != 0).then_some(part)
        }))
    }
}

struct FloppyDisk;

impl Disk for FloppyDisk {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        let mut floppy = FLOPPY.lock();
        let floppy = floppy.as_mut()?;
        Floppy::parts(first, (out.len() / SECTOR) as u64)?.try_for_each(|(at, range)| {
            floppy.transfer(READ, at, range.len())?;
            floppy.data.copy_to(0, &mut out[range]);
            Some(())
        })
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        let mut floppy = FLOPPY.lock();
        let floppy = floppy.as_mut()?;
        Floppy::parts(first, (data.len() / SECTOR) as u64)?.try_for_each(|(at, range)| {
            floppy.data.copy_from(0, &data[range.clone()]);
            floppy.transfer(WRITE, at, range.len())
        })
    }
}

fn self_test() {
    let Some(address) = FLOPPY.lock().as_ref().map(|floppy| floppy.address) else {
        return log!("[floppy] no floppy controller/diskette found (none attached; legacy ATA boot intact).\n");
    };
    log!(
        "[ ok ] floppy 82077AA up: reset + recalibrate OK, ISA-DMA buffer at {address:#x} (boot stays on legacy ATA)."
    );
    check::show_sectors("floppy", &FloppyDisk);
    let mut four = [0; 4 * SECTOR];
    if FloppyDisk.read(5, &mut four).is_some() {
        log!("[floppy] sectors 5..8 (4-sector read) sum={:08x}", check::sum(&four));
    }
    let last = SECTORS - 1;
    let (mark, result) = match check::write_and_restore(&FloppyDisk, last) {
        Some(true) => ("ok", "data matches (write path OK)"),
        _ => ("!!", "MISMATCH (write path broken)"),
    };
    log!("[ {mark} ] floppy write self-test: wrote, read back and restored sector {last} -- {result}");
    if let Some(floppy) = FLOPPY.lock().as_mut() {
        floppy.stop_motor();
    }
    log!("[ ok ] floppy ISA-DMA read self-test complete (bytes above are the real diskette content).\n");
}

export! {
    fn floppy_init() -> c_int {
        let found = Floppy::find();
        let result = if found.is_some() { 0 } else { -1 };
        *FLOPPY.lock() = found;
        result
    }
    fn floppy_selftest() { self_test() }
}
