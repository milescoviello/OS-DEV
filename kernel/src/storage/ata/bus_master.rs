use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use disk::SECTOR;

use super::Failure;
use super::drive::{Drive, HAS_FAILED, IS_BUSY};
use crate::log;
use crate::memory::PAGE;
use crate::pci;
use crate::port::Port;
use crate::shared::Buffer;
use crate::storage::MOST_AT_ONCE;
use crate::timer::poll;

const INTEL: u16 = 0x8086;
const PIIX3_IDE: u16 = 0x7010;
const PORTS_BAR: u8 = 4;

const COMMAND: u16 = 0;
const STATUS: u16 = 2;
const TABLE: u16 = 4;
const PORTS_PER_CHANNEL: u16 = 8;

const START: u8 = 0x01;
const TO_MEMORY: u8 = 0x08;
const IS_ACTIVE: u8 = 0x01;
const HAS_ERROR: u8 = 0x02;
const HAS_INTERRUPT: u8 = 0x04;

const READ_DMA: u8 = 0xC8;
const WRITE_DMA: u8 = 0xCA;
const MOST_MS: u64 = 2000;

const ENTRY: usize = 8;
const IS_LAST: u16 = 0x8000;

static ENDED_SHORT: AtomicU64 = AtomicU64::new(0);

pub fn ended_short() -> u64 {
    ENDED_SHORT.load(Relaxed)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Read,
    Write,
}

pub struct BusMaster {
    pub ports: u16,
    table: Buffer,
    pub data: Buffer,
}

impl BusMaster {
    pub fn find() -> Option<Self> {
        let device = pci::find(INTEL, PIIX3_IDE)?;
        let ports = Some(device.ports(PORTS_BAR)).filter(|&ports| ports != 0)?;
        device.enable_memory();
        let bus_master = Self { ports, table: Buffer::new(PAGE as usize)?, data: Buffer::new(MOST_AT_ONCE * SECTOR)? };
        // The table and its entries hold 32-bit addresses.
        if !bus_master.table.is_below_4_gib() || !bus_master.data.is_below_4_gib() {
            log!("[ata] DMA disabled: no memory below 4 GiB for its buffers");
            return None;
        }
        Some(bus_master)
    }

    fn port<T>(&self, drive: Drive, register: u16) -> Port<T> {
        // SAFETY: the device says its registers are here, and it only gets the addresses of its own buffers.
        unsafe { Port::new(self.ports + drive.channel() as u16 * PORTS_PER_CHANNEL + register) }
    }

    /// One entry per page, because the memory of an entry must not cross a 64 KiB boundary.
    fn fill_table(&self, len: usize) {
        let pages = len.div_ceil(PAGE as usize);
        for page in 0..pages {
            let start = page * PAGE as usize;
            let part = (len - start).min(PAGE as usize);
            self.table.write(page * ENTRY, self.data.address() as u32 + start as u32);
            self.table.write(page * ENTRY + 4, part as u16);
            self.table.write(page * ENTRY + 6, if page + 1 == pages { IS_LAST } else { 0 });
        }
    }

    pub fn transfer(&self, drive: Drive, first: u64, len: usize, direction: Direction) -> Result<(), Failure> {
        let (command, status) = (self.port::<u8>(drive, COMMAND), self.port::<u8>(drive, STATUS));
        let (to_memory, ata_command) = match direction {
            Direction::Read => (TO_MEMORY, READ_DMA),
            Direction::Write => (0, WRITE_DMA),
        };
        self.fill_table(len);
        command.write(0);
        self.port::<u32>(drive, TABLE).write(self.table.address() as u32);
        status.write(HAS_ERROR | HAS_INTERRUPT);
        command.write(to_memory);

        drive.drain();
        drive.wait_while_busy().ok_or(Failure::StaysBusy)?;
        drive.select_sectors(first, len / SECTOR, false);
        drive.command(ata_command);
        command.write(to_memory | START);
        let end = poll(MOST_MS, || Some(status.read()).filter(|status| status & (HAS_ERROR | IS_ACTIVE) != IS_ACTIVE));
        command.write(to_memory);

        let is_done = end.is_some_and(|end| end & (HAS_ERROR | HAS_INTERRUPT) == HAS_INTERRUPT);
        if end.is_some_and(|end| end & (HAS_ERROR | HAS_INTERRUPT) == 0) {
            ENDED_SHORT.fetch_add(1, Relaxed);
        }
        let has_error = status.read() & HAS_ERROR != 0;
        status.write(HAS_ERROR | HAS_INTERRUPT);
        drive.wait_while_busy().ok_or(Failure::StaysBusy)?;
        if is_done && !has_error && drive.status() & (HAS_FAILED | IS_BUSY) == 0 {
            return Ok(());
        }
        drive.drain();
        Err(Failure::Dma)
    }
}
