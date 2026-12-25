use core::ffi::c_int;
use core::sync::atomic::{Ordering::*, fence};

use capi::export;
use disk::{Disk, SECTOR};

use super::{MOST_AT_ONCE, check};
use crate::lock::TaskLock;
use crate::log;
use crate::memory::PAGE;
use crate::pci;
use crate::shared::{Buffer, Shared};
use crate::timer::poll;

const NVME: [u8; 3] = [0x01, 0x08, 0x02];
const QEMU: (u16, u16) = (0x1B36, 0x0010);
const REGISTERS: u64 = 0x4000;
const BARS: u8 = 0x10;

const CAPABILITIES: usize = 0x00;
const CONFIGURATION: usize = 0x14;
const STATUS: usize = 0x1C;
const ADMIN_SIZES: usize = 0x24;
const ADMIN_SUBMISSIONS: usize = 0x28;
const ADMIN_COMPLETIONS: usize = 0x30;
const DOORBELLS: usize = 0x1000;

const ENABLED: u32 = 1 << 0;
const ENTRIES_OF_64_AND_16_BYTES: u32 = 6 << 16 | 4 << 20;
const IS_READY: u32 = 1 << 0;
const HAS_FAILED: u32 = 1 << 1;
const MOST_MS_TO_SWITCH: u64 = 5000;
const MOST_MS: u64 = 10_000;

const ENTRIES: u16 = 8;
const SUBMISSION: usize = 64;
const COMPLETION: usize = 16;
const COMPLETIONS: usize = PAGE as usize;

const CREATE_SUBMISSIONS: u8 = 0x01;
const CREATE_COMPLETIONS: u8 = 0x05;
const IDENTIFY: u8 = 0x06;
const WRITE: u8 = 0x01;
const READ: u8 = 0x02;
const TRANSFERS: u16 = 1;
const IS_CONTIGUOUS: u32 = 1;
const FIRST_NAMESPACE: u32 = 1;

struct Queue {
    memory: Buffer,
    submitted: usize,
    completed: usize,
    tail: u16,
    head: u16,
    phase: u16,
}

#[derive(Default)]
struct Command {
    operation: u8,
    namespace: u32,
    pages: [u64; 2],
    details: [u32; 3],
}

struct Nvme {
    registers: Shared,
    admin: Queue,
    transfers: Queue,
    next_id: u16,
    data: Buffer,
    /// The controller reads the addresses of the third page and those after it from here.
    page_list: Buffer,
    sectors: u64,
    sector_size: u32,
}

static CONTROLLER: TaskLock<Option<Nvme>> = TaskLock::new(None);

impl Queue {
    fn new(index: usize, doorbell_size: usize) -> Option<Self> {
        let doorbell = DOORBELLS + 2 * index * doorbell_size;
        let memory = Buffer::new(COMPLETIONS + PAGE as usize)?;
        Some(Self { memory, submitted: doorbell, completed: doorbell + doorbell_size, tail: 0, head: 0, phase: 1 })
    }

    fn completions(&self) -> u64 {
        self.memory.address() + COMPLETIONS as u64
    }

    fn submit(&mut self, registers: &Shared, id: u16, command: &Command) {
        let at = usize::from(self.tail) * SUBMISSION;
        self.memory.copy_from(at, &[0; SUBMISSION]);
        self.memory.write(at, u32::from(command.operation) | u32::from(id) << 16);
        self.memory.write(at + 4, command.namespace);
        self.memory.write(at + 24, command.pages[0]);
        self.memory.write(at + 32, command.pages[1]);
        for (index, detail) in command.details.into_iter().enumerate() {
            self.memory.write(at + 40 + index * 4, detail);
        }
        self.tail = (self.tail + 1) % ENTRIES;
        fence(Release);
        registers.write(self.submitted, u32::from(self.tail));
    }

    fn next_completion(&mut self, registers: &Shared) -> Option<(u16, u16)> {
        let at = COMPLETIONS + usize::from(self.head) * COMPLETION;
        let status: u16 = self.memory.read(at + 14);
        if status & 1 != self.phase {
            return None;
        }
        fence(Acquire);
        let id = self.memory.read(at + 12);
        self.head = (self.head + 1) % ENTRIES;
        if self.head == 0 {
            self.phase ^= 1;
        }
        registers.write(self.completed, u32::from(self.head));
        Some((id, status >> 1))
    }

    /// An answer to an earlier command, which was given up, is skipped.
    fn run(&mut self, registers: &Shared, id: u16, command: &Command) -> Option<bool> {
        self.submit(registers, id, command);
        poll(MOST_MS, || self.next_completion(registers).filter(|&(answered, _)| answered == id))
            .map(|(_, status)| status == 0)
    }
}

impl Nvme {
    fn find() -> Option<Self> {
        let device = pci::find_class(NVME).or_else(|| pci::find(QEMU.0, QEMU.1))?;
        device.enable_memory();
        let start = device.memory(0).unwrap_or(0) | u64::from(device.read(BARS + 4)) << 32;
        if start == 0 {
            return None;
        }
        // SAFETY: the device says its registers are here, and it only gets the addresses of its own buffers.
        let registers = unsafe { Shared::registers(start..start + REGISTERS) };
        let capabilities: u64 = registers.read(CAPABILITIES);
        let doorbell_size = 4 << (capabilities >> 32 & 0xF);
        let smallest_page = capabilities >> 48 & 0xF;
        if smallest_page != 0 {
            return None;
        }
        let page_list = Buffer::new(PAGE as usize)?;
        let data = Buffer::new(MOST_AT_ONCE * SECTOR)?;
        for page in 1..data.len() / PAGE as usize {
            page_list.write((page - 1) * 8, data.address() + page as u64 * PAGE);
        }
        let mut controller = Self {
            admin: Queue::new(0, doorbell_size)?,
            transfers: Queue::new(TRANSFERS.into(), doorbell_size)?,
            registers,
            next_id: 0,
            data,
            page_list,
            sectors: 0,
            sector_size: 0,
        };
        controller.restart()?;
        controller.identify()?;
        controller.create_transfer_queue()?;
        Some(controller)
    }

    fn wait_until_ready(&self, is_ready: bool) -> Option<()> {
        let status = poll(MOST_MS_TO_SWITCH, || {
            let status: u32 = self.registers.read(STATUS);
            (status & HAS_FAILED != 0 || (status & IS_READY != 0) == is_ready).then_some(status)
        })?;
        (!is_ready || status & HAS_FAILED == 0).then_some(())
    }

    fn restart(&self) -> Option<()> {
        self.registers.write(CONFIGURATION, self.registers.read::<u32>(CONFIGURATION) & !ENABLED);
        self.wait_until_ready(false)?;
        let last = u32::from(ENTRIES) - 1;
        self.registers.write(ADMIN_SIZES, last << 16 | last);
        self.registers.write(ADMIN_SUBMISSIONS, self.admin.memory.address());
        self.registers.write(ADMIN_COMPLETIONS, self.admin.completions());
        self.registers.write(CONFIGURATION, ENABLED | ENTRIES_OF_64_AND_16_BYTES);
        self.wait_until_ready(true)
    }

    fn new_id(&mut self) -> u16 {
        self.next_id = self.next_id.wrapping_add(1);
        self.next_id
    }

    fn run_admin(&mut self, command: &Command) -> Option<()> {
        let id = self.new_id();
        self.admin.run(&self.registers, id, command)?.then_some(())
    }

    fn identify(&mut self) -> Option<()> {
        const FORMATS: usize = 128;
        let command = Command {
            operation: IDENTIFY,
            namespace: FIRST_NAMESPACE,
            pages: [self.data.address(), 0],
            ..Command::default()
        };
        self.run_admin(&command)?;
        let blocks: u64 = self.data.read(0);
        let format = usize::from(self.data.read::<u8>(26) & 0x0F);
        let size_bits = self.data.read::<u8>(FORMATS + format * 4 + 2);
        if blocks == 0 || !(9..=16).contains(&size_bits) {
            return None;
        }
        self.sector_size = 1 << size_bits;
        self.sectors = blocks.checked_mul(u64::from(self.sector_size) / SECTOR as u64)?;
        Some(())
    }

    fn create_transfer_queue(&mut self) -> Option<()> {
        let size_and_index = (u32::from(ENTRIES) - 1) << 16 | u32::from(TRANSFERS);
        for (operation, address, details) in [
            (CREATE_COMPLETIONS, self.transfers.completions(), IS_CONTIGUOUS),
            (CREATE_SUBMISSIONS, self.transfers.memory.address(), u32::from(TRANSFERS) << 16 | IS_CONTIGUOUS),
        ] {
            self.run_admin(&Command {
                operation,
                pages: [address, 0],
                details: [size_and_index, details, 0],
                ..Command::default()
            })?;
        }
        Some(())
    }

    fn transfer(&mut self, operation: u8, first: u64, len: usize) -> Option<bool> {
        let data = self.data.address();
        let second = match len.div_ceil(PAGE as usize) {
            0 | 1 => 0,
            2 => data + PAGE,
            _ => self.page_list.address(),
        };
        let id = self.new_id();
        let command = Command {
            operation,
            namespace: FIRST_NAMESPACE,
            pages: [data, second],
            details: [first as u32, (first >> 32) as u32, (len / SECTOR) as u32 - 1],
        };
        let result = self.transfers.run(&self.registers, id, &command);
        if result.is_none() {
            log!("[nvme] command {id} timed out -- taking the controller offline");
        }
        result
    }

    fn can_transfer(&self, first: u64, len: usize) -> bool {
        let end = first.checked_add((len / SECTOR) as u64);
        self.sector_size as usize == SECTOR && len != 0 && end.is_some_and(|end| end <= self.sectors)
    }
}

fn run(first: u64, len: usize, run: impl FnOnce(&mut Nvme) -> Option<bool>) -> Option<()> {
    let mut controller = CONTROLLER.lock();
    let result =
        controller.as_mut().filter(|nvme| len <= MOST_AT_ONCE * SECTOR && nvme.can_transfer(first, len)).map(run)?;
    if result.is_none() {
        *controller = None;
    }
    result?.then_some(())
}

pub fn sectors() -> Option<u64> {
    CONTROLLER.lock().as_ref().map(|nvme| nvme.sectors)
}

pub fn read(first: u64, out: &mut [u8]) -> Option<()> {
    run(first, out.len(), |nvme| {
        nvme.transfer(READ, first, out.len()).inspect(|&is_read| {
            if is_read {
                nvme.data.copy_to(0, out);
            }
        })
    })
}

pub fn write(first: u64, data: &[u8]) -> Option<()> {
    run(first, data.len(), |nvme| {
        nvme.data.copy_from(0, data);
        nvme.transfer(WRITE, first, data.len())
    })
}

struct NvmeDisk;

impl Disk for NvmeDisk {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        read(first, out)
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        write(first, data)
    }
}

fn self_test() {
    let found = CONTROLLER.lock().as_ref().map(|nvme| (nvme.sectors, nvme.sector_size));
    let Some((sectors, sector_size)) = found else {
        return log!("[nvme] no NVMe controller found (none attached; legacy ATA boot intact).\n");
    };
    log!(
        "[ ok ] NVMe up: namespace 1 has sectors of {sector_size} bytes, {} MiB (boot stays on legacy ATA).",
        sectors / 2048
    );
    log!("[nvme] capacity in 512B sectors = {sectors} (LBA size = {sector_size})");
    if sector_size as usize != SECTOR {
        return log!("[nvme] LBA size {sector_size} != 512: IO self-test skipped (device up, identify OK).\n");
    }
    check::show_sectors("nvme", &NvmeDisk);
    check::compare_long_read("nvme", &NvmeDisk, sectors);
    check::check_write("nvme", &NvmeDisk, sectors);
    log!("[ ok ] NVMe read self-test complete (bytes above are the real disk content).\n");
}

export! {
    fn nvme_init() -> c_int {
        let found = Nvme::find();
        let result = if found.is_some() { 0 } else { -1 };
        *CONTROLLER.lock() = found;
        result
    }
    fn nvme_selftest() { self_test() }
}
