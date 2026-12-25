use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use disk::SECTOR;

use crate::port::Port;
use crate::timer::poll;

const CHANNELS: [u16; 2] = [0x1F0, 0x170];
const DATA: u16 = 0;
const ERROR: u16 = 1;
pub const FEATURES: u16 = 1;
pub const COUNT: u16 = 2;
pub const SECTOR_LOW: u16 = 3;
pub const SECTOR_MIDDLE: u16 = 4;
pub const SECTOR_HIGH: u16 = 5;
const SELECT: u16 = 6;
const STATUS: u16 = 7;
const COMMAND: u16 = 7;

pub const HAS_FAILED: u8 = 0x01;
pub const HAS_DATA: u8 = 0x08;
pub const IS_BUSY: u8 = 0x80;
const NO_DRIVE: [u8; 2] = [0x00, 0xFF];

const SECOND_DRIVE: u8 = 0x10;
const BY_SECTOR: u8 = 0x40;
const ALWAYS_SET: u8 = 0xA0;

const MOST_MS: u64 = 2000;
const MOST_STALE_SECTORS: usize = 512;
const READS_PER_400_NS: usize = 4;

#[unsafe(export_name = "g_ata_drained_sectors")]
static DRAINED: AtomicU64 = AtomicU64::new(0);
#[unsafe(export_name = "g_ata_drain_stuck")]
static STUCK: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Drive(u8);

impl Drive {
    pub const ALL: [Self; 4] = [Self(0), Self(1), Self(2), Self(3)];

    pub fn index(self) -> usize {
        self.0.into()
    }

    pub fn channel(self) -> usize {
        self.index() / 2
    }

    fn port<T>(self, register: u16) -> Port<T> {
        // SAFETY: these are the ports of the PC's two disk channels, and the callers take turns.
        unsafe { Port::new(CHANNELS[self.channel()] + register) }
    }

    pub fn register(self, register: u16) -> Port<u8> {
        self.port(register)
    }

    pub fn data(self) -> Port<u16> {
        self.port(DATA)
    }

    pub fn status(self) -> u8 {
        self.register(STATUS).read()
    }

    pub fn error(self) -> u8 {
        self.register(ERROR).read()
    }

    pub fn command(self, command: u8) {
        self.register(COMMAND).write(command);
    }

    fn place(self) -> u8 {
        if self.0 & 1 != 0 { SECOND_DRIVE } else { 0 }
    }

    /// The drive needs 400 ns before its status counts, and each read of the status takes 100 ns.
    pub fn select(self) {
        self.register(SELECT).write(ALWAYS_SET | self.place());
        (0..READS_PER_400_NS).for_each(|_| {
            self.status();
        });
    }

    /// Each register takes a high byte and then a low one, so the short form is the end of the long one.
    pub fn select_sectors(self, first: u64, count: usize, is_long: bool) {
        let [low, middle, high, top, fifth, sixth, ..] = first.to_le_bytes();
        let [count_low, count_high, ..] = count.to_le_bytes();
        let top_of_short = if is_long { 0 } else { ALWAYS_SET | top & 0x0F };
        self.register(SELECT).write(BY_SECTOR | self.place() | top_of_short);
        let long = [count_high, top, fifth, sixth];
        let short = [count_low, low, middle, high];
        for bytes in is_long.then_some(long).into_iter().chain([short]) {
            let registers = [COUNT, SECTOR_LOW, SECTOR_MIDDLE, SECTOR_HIGH];
            registers.into_iter().zip(bytes).for_each(|(register, byte)| self.register(register).write(byte));
        }
    }

    /// A CD-ROM refuses this, but leaves its signature in the sector registers.
    pub fn identify(self) -> Option<()> {
        const IDENTIFY: u8 = 0xEC;
        self.select();
        if NO_DRIVE.contains(&self.status()) {
            return None;
        }
        [COUNT, SECTOR_LOW, SECTOR_MIDDLE, SECTOR_HIGH]
            .into_iter()
            .for_each(|register| self.register(register).write(0));
        self.command(IDENTIFY);
        (self.status() != 0).then_some(())?;
        self.wait_while_busy()
    }

    pub fn signature(self) -> [u8; 2] {
        [SECTOR_MIDDLE, SECTOR_HIGH].map(|register| self.register(register).read())
    }

    pub fn wait_while_busy(self) -> Option<()> {
        poll(MOST_MS, || (self.status() & IS_BUSY == 0).then_some(()))
    }

    pub fn wait_for_data(self) -> Option<()> {
        let has_data = poll(MOST_MS, || match self.status() {
            status if status & HAS_FAILED != 0 => Some(false),
            status if status & (IS_BUSY | HAS_DATA) == HAS_DATA => Some(true),
            _ => None,
        });
        has_data.filter(|&has_data| has_data).map(|_| ())
    }

    /// A transfer that was given up can leave data in the drive, which the next one would take for its own.
    pub fn drain(self) {
        for _ in 0..MOST_STALE_SECTORS {
            if self.wait_while_busy().is_none() {
                break;
            }
            if self.status() & HAS_DATA == 0 {
                return;
            }
            self.data().read_into(&mut [0; SECTOR]);
            DRAINED.fetch_add(1, Relaxed);
        }
        STUCK.fetch_add(1, Relaxed);
    }
}
