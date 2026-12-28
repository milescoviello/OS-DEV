use std::ffi::c_int;
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use super::code::{CODE, STACK};
use crate::linux::*;
use crate::memory::PAGE;

unsafe extern "C" {
    fn ioctl(file: c_int, request: u64, argument: *mut u8) -> c_int;
}

const CREATE_MACHINE: u64 = 0xAE01;
const CHECK_EXTENSION: u64 = 0xAE03;
const SHARED_BYTES: u64 = 0xAE04;
const SUPPORTED_FEATURES: u64 = 0xC008_AE05;
const CREATE_CPU: u64 = 0xAE41;
const TAKE_WRITTEN: u64 = 0x4010_AE42;
const SET_REGION: u64 = 0x4020_AE46;
const RUN: u64 = 0xAE80;
const GET_REGISTERS: u64 = 0x8090_AE81;
const SET_REGISTERS: u64 = 0x4090_AE82;
const GET_SYSTEM: u64 = 0x8138_AE83;
const SET_SYSTEM: u64 = 0x4138_AE84;
const INTERRUPT: u64 = 0x4004_AE86;
const SET_FEATURES: u64 = 0x4008_AE90;

const MEMORY: usize = 0x20_0000;
const TABLES: usize = 0x1_0000;
const VECTORS: usize = 0x1_8000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Out(u16, Written),
    In(u16, u8, u32),
    Halt,
    Write(u64, u32, u64),
    Read(u64, u32),
    WindowIsOpen,
    Shutdown,
    Other(u32, u64),
}

pub type Written = [u8; 8];

pub struct Machine {
    system: File,
    machine: OwnedFd,
    pub memory: Map,
}

pub struct Cpu {
    file: OwnedFd,
    pub shared: Map,
}

fn ask(file: c_int, request: u64, argument: usize) -> Result<i32, i32> {
    let request = i64::from(request as i32).cast_unsigned();
    // SAFETY: the callers pass a number or the address of a structure that belongs to the request.
    result(unsafe { ioctl(file, request, std::ptr::with_exposed_provenance_mut(argument)) })
}

impl Machine {
    pub fn new() -> Option<Self> {
        let system = File::options().read(true).write(true).open("/dev/kvm").ok()?;
        let number = ask(system.as_raw_fd(), CREATE_MACHINE, 0).expect("KVM_CREATE_VM");
        // SAFETY: nobody else owns the new descriptor.
        let machine = unsafe { OwnedFd::from_raw_fd(number) };
        let memory = Map::anonymous(MEMORY);
        let new = Self { system, machine, memory };
        new.set_region(0, 0, MEMORY as u64, new.memory.address(), 1).expect("KVM_SET_USER_MEMORY_REGION");
        Some(new)
    }

    pub fn with_chips() -> Self {
        const CREATE_CHIPS: u64 = 0xAE60;
        const CREATE_TIMER: u64 = 0x4040_AE77;
        let machine = Self::new().expect("a machine");
        machine.ask_machine(CREATE_CHIPS, 0).expect("KVM_CREATE_IRQCHIP");
        machine.ask_machine(CREATE_TIMER, [0_u32; 16].as_ptr().addr()).expect("KVM_CREATE_PIT2");
        machine
    }

    pub fn ask_machine(&self, request: u64, argument: usize) -> Result<i32, i32> {
        ask(self.machine.as_raw_fd(), request, argument)
    }

    pub fn pulse(&self, line: u32) {
        const SET_LINE: u64 = 0x4008_AE61;
        for level in [1, 0] {
            self.ask_machine(SET_LINE, [line, level].as_ptr().addr()).expect("KVM_IRQ_LINE");
        }
    }

    pub fn ask(&self, request: u64, argument: usize) -> Result<i32, i32> {
        ask(self.system.as_raw_fd(), request, argument)
    }

    pub fn has(&self, extension: usize) -> i32 {
        self.ask(CHECK_EXTENSION, extension).expect("KVM_CHECK_EXTENSION")
    }

    pub fn set_region(&self, number: u32, start: u64, len: u64, place: usize, flags: u32) -> Result<i32, i32> {
        let region = [u64::from(flags) << 32 | u64::from(number), start, len, place as u64];
        ask(self.machine.as_raw_fd(), SET_REGION, region.as_ptr().addr())
    }

    pub fn take_written(&self) -> Vec<u64> {
        let mut written = vec![0_u64; MEMORY / PAGE / 64];
        let wanted = [0, written.as_mut_ptr().addr()];
        ask(self.machine.as_raw_fd(), TAKE_WRITTEN, wanted.as_ptr().addr()).expect("KVM_GET_DIRTY_LOG");
        let bits = written
            .iter()
            .zip((0..).step_by(64))
            .flat_map(|(word, first)| (0..64).filter(move |bit| word >> bit & 1 != 0).map(move |bit| first + bit));
        bits.collect()
    }

    pub fn put(&self, address: u64, bytes: &[u8]) {
        bytes.iter().zip(address as usize..).for_each(|(&byte, at)| self.memory.set(at, byte));
    }

    pub fn word(&self, address: u64) -> u64 {
        self.memory.get(address as usize)
    }

    pub fn features(&self) -> Vec<[u32; 10]> {
        const MOST: usize = 128;
        let mut list = vec![0_u32; 2 + 10 * MOST];
        list[0] = MOST as u32;
        self.ask(SUPPORTED_FEATURES, list.as_mut_ptr().addr()).expect("KVM_GET_SUPPORTED_CPUID");
        list[2..].as_chunks().0[..list[0] as usize].to_vec()
    }

    pub fn cpu(&self, number: usize) -> Cpu {
        let file = ask(self.machine.as_raw_fd(), CREATE_CPU, number).expect("KVM_CREATE_VCPU");
        // SAFETY: nobody else owns the new descriptor.
        let file = unsafe { OwnedFd::from_raw_fd(file) };
        let bytes = self.ask(SHARED_BYTES, 0).expect("KVM_GET_VCPU_MMAP_SIZE") as usize;
        let shared = Map::shared(std::os::fd::AsFd::as_fd(&file), bytes).expect("mmap of the CPU");
        let cpu = Cpu { file, shared };
        let mut list: Vec<u32> = vec![0; 2];
        list.extend(self.features().as_flattened());
        list[0] = (list.len() as u32 - 2) / 10;
        cpu.ask(SET_FEATURES, list.as_ptr().addr()).expect("KVM_SET_CPUID2");
        cpu
    }

    pub fn fill_tables(&self) {
        let table = |level: usize| TABLES + level * PAGE;
        self.memory.set(table(0), table(1) as u64 | 3);
        self.memory.set(table(1), table(2) as u64 | 3);
        self.memory.set(table(1) + 3 * 8, table(3) as u64 | 3);
        for at in 0..512 {
            self.memory.set(table(2) + 8 * at, (at as u64) << 21 | 0x83);
            self.memory.set(table(3) + 8 * at, 3 << 30 | (at as u64) << 21 | 0x83);
        }
    }

    pub fn put_segments(&self, address: u64) {
        const NONE_CODE_DATA: [u64; 3] = [0, 0x00AF_9B00_0000_FFFF, 0x00CF_9300_0000_FFFF];
        for (segment, at) in NONE_CODE_DATA.iter().zip((address..).step_by(8)) {
            self.put(at, &segment.to_le_bytes());
        }
    }

    pub fn set_vector(&self, vector: usize, address: u64) {
        const CODE_SEGMENT: u64 = 8;
        const PRESENT_GATE: u64 = 0x8E00 << 32;
        let low = address & 0xFFFF | CODE_SEGMENT << 16 | PRESENT_GATE | (address >> 16 & 0xFFFF) << 48;
        self.memory.set(VECTORS + 16 * vector, low);
        self.memory.set(VECTORS + 16 * vector + 8, address >> 32);
    }
}

pub const RAX: usize = 0;
pub const RSP: usize = 6;
pub const R8: usize = 8;
pub const RIP: usize = 16;
pub const FLAGS: usize = 17;

impl Cpu {
    pub fn ask(&self, request: u64, argument: usize) -> Result<i32, i32> {
        ask(self.file.as_raw_fd(), request, argument)
    }

    pub fn registers(&self) -> [u64; 18] {
        let mut registers = [0; 18];
        self.ask(GET_REGISTERS, registers.as_mut_ptr().addr()).expect("KVM_GET_REGS");
        registers
    }

    pub fn set_registers(&self, registers: &[u64; 18]) {
        self.ask(SET_REGISTERS, registers.as_ptr().addr()).expect("KVM_SET_REGS");
    }

    pub fn start(&self, stack: u64) {
        let mut registers = [0; 18];
        (registers[RIP], registers[RSP], registers[FLAGS]) = (CODE, stack, 2);
        self.set_registers(&registers);
    }

    fn system(&self) -> [u64; 39] {
        let mut system = [0; 39];
        self.ask(GET_SYSTEM, system.as_mut_ptr().addr()).expect("KVM_GET_SREGS");
        system
    }

    pub fn use_real_mode(&self) {
        let mut system = self.system();
        for segment in 0..6 {
            system[3 * segment] = 0;
            system[3 * segment + 1] &= 0xFFFF_0000_FFFF_FFFF;
        }
        self.ask(SET_SYSTEM, system.as_ptr().addr()).expect("KVM_SET_SREGS");
        self.start(STACK);
    }

    pub fn use_long_mode(&self, stack: u64) {
        const CONTROLS: usize = 28;
        const VECTORS_AT: usize = 26;
        const LIMIT: u64 = 0xFFFF_FFFF;
        let code: u64 = u64::from_le_bytes([0xB, 1, 0, 0, 1, 1, 1, 0]);
        let data: u64 = u64::from_le_bytes([0x3, 1, 0, 1, 1, 0, 1, 0]);
        let mut system = self.system();
        for segment in 0..6 {
            let (selector, kind) = if segment == 0 { (8, code) } else { (16, data) };
            system[3 * segment] = 0;
            system[3 * segment + 1] = LIMIT | selector << 32 | (kind & 0xFFFF) << 48;
            system[3 * segment + 2] = kind >> 16;
        }
        (system[VECTORS_AT], system[VECTORS_AT + 1]) = (VECTORS as u64, 0xFFF);
        system[CONTROLS] = 0x8000_0011;
        system[CONTROLS + 2] = TABLES as u64;
        system[CONTROLS + 3] = 0x20;
        system[CONTROLS + 5] = 0x500;
        self.ask(SET_SYSTEM, system.as_ptr().addr()).expect("KVM_SET_SREGS");
        self.start(stack);
    }

    pub fn set_table(&self, address: u64, limit: u64) {
        const TABLE_AT: usize = 24;
        let mut system = self.system();
        (system[TABLE_AT], system[TABLE_AT + 1]) = (address, limit);
        self.ask(SET_SYSTEM, system.as_ptr().addr()).expect("KVM_SET_SREGS");
    }

    pub fn interrupt(&self, vector: u32) -> Result<i32, i32> {
        self.ask(INTERRUPT, (&raw const vector).addr())
    }

    pub fn run(&self) -> Result<Exit, i32> {
        const DETAILS: usize = 32;
        self.ask(RUN, 0)?;
        let at = |offset: usize| DETAILS + offset;
        let shared = &self.shared;
        Ok(match shared.get::<u32>(8) {
            2 => {
                let (bytes, port, count) =
                    (shared.get::<u8>(at(1)), shared.get::<u16>(at(2)), shared.get::<u32>(at(4)));
                if shared.get::<u8>(at(0)) == 0 {
                    return Ok(Exit::In(port, bytes, count));
                }
                let data = shared.get::<u64>(at(8)) as usize;
                let len = (usize::from(bytes) * count as usize).min(8);
                let written = std::array::from_fn(|at| if at < len { shared.get(data + at) } else { 0 });
                Exit::Out(port, written)
            }
            5 => Exit::Halt,
            6 => {
                let (address, bytes) = (shared.get(at(0)), shared.get::<u32>(at(16)));
                let value = shared.get::<u64>(at(8)) & u64::MAX >> (64 - 8 * bytes);
                if shared.get::<u8>(at(20)) != 0 {
                    Exit::Write(address, bytes, value)
                } else {
                    Exit::Read(address, bytes)
                }
            }
            7 => Exit::WindowIsOpen,
            8 => Exit::Shutdown,
            other => Exit::Other(other, shared.get(at(0))),
        })
    }

    pub fn answer_read(&self, value: u64) {
        self.shared.set(40, value);
    }

    pub fn answer_in(&self, bytes: &[u8]) {
        let data = self.shared.get::<u64>(40) as usize;
        bytes.iter().zip(data..).for_each(|(&byte, at)| self.shared.set(at, byte));
    }
}
