use disk::{Disk, SECTOR};

use super::{MOST_AT_ONCE, check};
use crate::lock::TaskLock;
use crate::log;
use crate::memory::PAGE;
use crate::once::Once;
use crate::pci;
use crate::shared::{Buffer, Shared};
use crate::timer::poll;

const AHCI: [u8; 3] = [0x01, 0x06, 0x01];
const REGISTERS_BAR: u8 = 5;
const REGISTERS: u64 = 0x2000;
const PORTS: usize = 32;
const FIRST_PORT: usize = 0x100;
const PORT_SIZE: usize = 0x80;

const CAPABILITIES: usize = 0x00;
const HAS_64_BIT_ADDRESSES: u32 = 1 << 31;
const CONTROL: usize = 0x04;
const USES_AHCI: u32 = 1 << 31;
const IMPLEMENTED: usize = 0x0C;

#[derive(Clone, Copy)]
enum Register {
    CommandList = 0x00,
    Received = 0x08,
    Interrupts = 0x10,
    Command = 0x18,
    TaskFile = 0x20,
    Signature = 0x24,
    SataStatus = 0x28,
    SataError = 0x30,
    Issued = 0x38,
}

const STARTED: u32 = 1 << 0;
const RECEIVES: u32 = 1 << 4;
const RECEIVER_RUNS: u32 = 1 << 14;
const LIST_RUNS: u32 = 1 << 15;
const HAS_FAILED: u32 = 1 << 0;
const IS_BUSY: u32 = 1 << 3 | 1 << 7;
const TASK_FILE_ERROR: u32 = 1 << 30;
const LINK_MASK: u32 = 0x0F;
const LINK_IS_UP: u32 = 0x03;
const IS_SATA_DISK: u32 = 0x0000_0101;
const EVERYTHING: u32 = u32::MAX;

const LIST: usize = 0x000;
const RECEIVED: usize = 0x400;
const TABLE: usize = 0x800;
const TABLE_ENTRIES: usize = TABLE + 0x80;
const DATA: usize = PAGE as usize;
const IS_WRITE: u32 = 1 << 6;
const ONE_ENTRY: u32 = 1 << 16;
const REQUEST_WORDS: u32 = 5;
const REQUEST: u8 = 0x27;
const IS_COMMAND: u8 = 0x80;
const BY_SECTOR: u8 = 0x40;

const IDENTIFY: u8 = 0xEC;
const READ: u8 = 0x25;
const WRITE: u8 = 0x35;

const MOST_MS_TO_SWITCH: u64 = 500;
const MOST_MS_BUSY: u64 = 1000;
const MOST_MS: u64 = 5000;

struct Port {
    registers: &'static Shared,
    start: usize,
    memory: Buffer,
}

struct Ahci {
    disks: [Option<(TaskLock<Port>, u64)>; PORTS],
}

static AHCI_DISKS: Once<Option<Ahci>> = Once::new();

fn stop_port(registers: &Shared, start: usize) {
    let command = start + Register::Command as usize;
    registers.write(command, registers.read::<u32>(command) & !(STARTED | RECEIVES));
    let runs = || registers.read::<u32>(command) & (LIST_RUNS | RECEIVER_RUNS) != 0;
    poll(MOST_MS_TO_SWITCH, || (!runs()).then_some(()));
}

impl Port {
    fn read(&self, register: Register) -> u32 {
        self.registers.read(self.start + register as usize)
    }

    fn write(&self, register: Register, value: u32) {
        self.registers.write(self.start + register as usize, value);
    }

    fn write_address(&self, register: Register, address: u64) {
        self.write(register, address as u32);
        self.registers.write(self.start + register as usize + 4, (address >> 32) as u32);
    }

    fn stop(&self) {
        stop_port(self.registers, self.start);
    }

    fn start(&self) {
        poll(MOST_MS_TO_SWITCH, || (self.read(Register::Command) & LIST_RUNS == 0).then_some(()));
        self.write(Register::Command, self.read(Register::Command) | RECEIVES | STARTED);
    }

    fn recover(&self) {
        self.stop();
        self.write(Register::SataError, EVERYTHING);
        self.write(Register::Interrupts, EVERYTHING);
        self.start();
    }

    fn open(registers: &'static Shared, index: usize) -> Option<Self> {
        let start = FIRST_PORT + index * PORT_SIZE;
        let read = |register: Register| registers.read::<u32>(start + register as usize);
        if read(Register::SataStatus) & LINK_MASK != LINK_IS_UP || read(Register::Signature) != IS_SATA_DISK {
            return None;
        }
        let memory = Buffer::new(DATA + MOST_AT_ONCE * SECTOR)?;
        if registers.read::<u32>(CAPABILITIES) & HAS_64_BIT_ADDRESSES == 0 && !memory.is_below_4_gib() {
            log!("[ahci] port {index}: no memory below 4 GiB, which this controller needs");
            return None;
        }
        let port = Self { registers, start, memory };
        port.stop();
        port.write_address(Register::CommandList, port.memory.address() + LIST as u64);
        port.write_address(Register::Received, port.memory.address() + RECEIVED as u64);
        port.recover();
        Some(port)
    }

    fn fill_command(&self, command: u8, first: u64, len: usize) {
        let (address, sectors) = (self.memory.address(), (len / SECTOR) as u16);
        let table = address + TABLE as u64;
        let direction = if command == WRITE { IS_WRITE } else { 0 };
        for (word, value) in
            [REQUEST_WORDS | direction | ONE_ENTRY, 0, table as u32, (table >> 32) as u32].iter().enumerate()
        {
            self.memory.write(LIST + word * 4, *value);
        }
        let data = address + DATA as u64;
        for (word, value) in [data as u32, (data >> 32) as u32, 0, len as u32 - 1].iter().enumerate() {
            self.memory.write(TABLE_ENTRIES + word * 4, *value);
        }
        let [a, b, c, d, e, f, ..] = first.to_le_bytes();
        let [low, high] = if command == IDENTIFY { [0, 0] } else { sectors.to_le_bytes() };
        let addressing = if command == IDENTIFY { 0 } else { BY_SECTOR };
        let request = [REQUEST, IS_COMMAND, command, 0, a, b, c, addressing, d, e, f, 0, low, high, 0, 0, 0, 0, 0, 0];
        self.memory.copy_from(TABLE, &request);
    }

    /// Moves the data through the port's own buffer. A disk that answers too late can then only write there.
    fn run(&self, command: u8, first: u64, len: usize) -> Option<()> {
        let is_free = || (self.read(Register::TaskFile) & IS_BUSY == 0).then_some(());
        if poll(MOST_MS_BUSY, is_free).is_none() {
            self.recover();
            return None;
        }
        self.fill_command(command, first, len);
        self.write(Register::Interrupts, EVERYTHING);
        self.write(Register::Issued, 1);
        let has_error = || self.read(Register::Interrupts) & TASK_FILE_ERROR != 0;
        let is_done = poll(MOST_MS, || (has_error() || self.read(Register::Issued) & 1 == 0).then_some(())).is_some();
        if !is_done || has_error() || self.read(Register::TaskFile) & HAS_FAILED != 0 {
            self.recover();
            return None;
        }
        Some(())
    }

    fn sectors(&self) -> Option<u64> {
        const HAS_LONG_ADDRESSES: u16 = 1 << 10;
        self.run(IDENTIFY, 0, SECTOR)?;
        let word = |index: usize| self.memory.read::<u16>(DATA + index * 2);
        let number =
            |words: core::ops::Range<usize>| words.rev().fold(0, |number, at| number << 16 | u64::from(word(at)));
        let long = Some(number(100..104)).filter(|&sectors| word(83) & HAS_LONG_ADDRESSES != 0 && sectors != 0);
        Some(long.unwrap_or_else(|| number(60..62)))
    }
}

impl Ahci {
    fn find() -> Option<Self> {
        static REGISTERS_OF_FIRST: Once<Shared> = Once::new();
        let device = pci::find_class(AHCI)?;
        device.enable_registers();
        let start = device.memory(REGISTERS_BAR)?;
        // SAFETY: the device says its registers are here, and it only gets the addresses of its own buffers.
        let registers = REGISTERS_OF_FIRST.get(|| unsafe { Shared::registers(start..start + REGISTERS) });
        registers.write(CONTROL, registers.read::<u32>(CONTROL) | USES_AHCI);
        let implemented: u32 = registers.read(IMPLEMENTED);
        let present = || (0..PORTS).filter(|index| implemented >> index & 1 != 0);
        present().for_each(|index| stop_port(registers, FIRST_PORT + index * PORT_SIZE));
        device.let_it_use_memory();
        let mut ports = present().filter_map(|index| Port::open(registers, index)).map(|port| {
            let sectors = port.sectors().unwrap_or(0);
            (TaskLock::new(port), sectors)
        });
        Some(Self { disks: core::array::from_fn(|_| ports.next()) })
    }
}

fn disk(index: usize) -> Option<&'static (TaskLock<Port>, u64)> {
    AHCI_DISKS.get(Ahci::find).as_ref()?.disks.get(index)?.as_ref()
}

pub fn sectors(index: usize) -> Option<u64> {
    disk(index).map(|disk| disk.1)
}

pub fn read(index: usize, first: u64, out: &mut [u8]) -> Option<()> {
    let port = disk(index)?.0.lock();
    for (part, first) in out.chunks_mut(MOST_AT_ONCE * SECTOR).zip((first..).step_by(MOST_AT_ONCE)) {
        port.run(READ, first, part.len())?;
        port.memory.copy_to(DATA, part);
    }
    Some(())
}

pub fn write(index: usize, first: u64, data: &[u8]) -> Option<()> {
    let port = disk(index)?.0.lock();
    for (part, first) in data.chunks(MOST_AT_ONCE * SECTOR).zip((first..).step_by(MOST_AT_ONCE)) {
        port.memory.copy_from(DATA, part);
        port.run(WRITE, first, part.len())?;
    }
    Some(())
}

struct AhciDisk(usize);

impl Disk for AhciDisk {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        read(self.0, first, out)
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        write(self.0, first, data)
    }
}

pub fn self_test() {
    let disks = || (0..PORTS).map_while(|index| Some((index, sectors(index)?)));
    let count = disks().count();
    let Some((_, first_sectors)) = disks().next() else {
        return log!("[ahci] no AHCI SATA disk found (none attached; legacy ATA boot intact).\n");
    };
    log!("[ ok ] AHCI HBA up: {count} SATA disk(s) via DMA (boot stays on legacy ATA).");
    for (index, sectors) in disks() {
        log!("[ ok ] ahci{index}: {sectors} sectors ({} MiB) via IDENTIFY DEVICE.", sectors / 2048);
    }
    check::show_sectors("ahci", &AhciDisk(0));
    check::compare_long_read("ahci", &AhciDisk(0), first_sectors);
    log!("[ ok ] AHCI read self-test complete (bytes above are the real disk content).\n");
}
