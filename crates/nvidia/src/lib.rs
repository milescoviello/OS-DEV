#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod channel;
mod engines;
mod falcon;
mod firmware;
mod memory;
pub mod nouveau;
mod power;
mod registers;
mod rom;
mod scripts;
mod security;
#[cfg(test)]
mod tests;

use alloc::boxed::Box;
use core::fmt::Arguments;
use core::time::Duration;

pub use firmware::Files;
use registers::{Registers, say};
use rom::Rom;

const IDENTITY: u32 = 0x00_0000;
const START_STATE: u32 = 0x02_240C;
const HAS_STARTED: u32 = 1 << 1;
const FIRST_WITH_SIGNED_SCRIPTS: u32 = 0x120;

pub trait Card {
    fn read(&mut self, register: u32) -> u32;
    fn write(&mut self, register: u32, value: u32);
    fn read_byte(&mut self, register: u32) -> u8;
    fn write_byte(&mut self, register: u32, value: u8);
    fn read_memory(&mut self, offset: u32) -> u32;
    fn write_memory(&mut self, offset: u32, value: u32);
    fn replace_rom_shadow(&mut self, is_on: bool) -> bool;
    fn wait(&mut self, time: Duration);
    fn microseconds(&mut self) -> u64;
    fn log(&mut self, message: Arguments);
}

pub struct Setup {
    pub may_write: bool,
    pub ids: u32,
    pub memory_window: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Description {
    pub identity: u32,
    pub memory_mib: u32,
    pub has_started: bool,
}

impl Description {
    pub fn chip(&self) -> u32 {
        self.identity >> 20 & 0x1FF
    }

    pub fn memory_bytes(&self) -> u64 {
        u64::from(self.memory_mib) << 20
    }
}

pub struct Driver {
    registers: Registers,
    memory_window: u64,
    description: Description,
}

impl Driver {
    pub fn start(card: Box<dyn Card + Send>, setup: &Setup) -> Option<Self> {
        let mut registers = Registers::new(card, setup.may_write);
        registers.check_writes();
        let identity = registers.read(IDENTITY);
        if matches!(identity, 0 | u32::MAX) {
            say!(registers, "the card does not answer: its identity reads {identity:#010x}");
            return None;
        }
        let description = Description { identity, memory_mib: 0, has_started: false };
        let mut driver = Self { registers, memory_window: setup.memory_window, description };
        let is_running = driver.registers.read(START_STATE) & HAS_STARTED != 0;
        let state = if is_running { "has been started" } else { "has to be started" };
        say!(driver.registers, "chip {:#x}, revision {:02x}, {state}", description.chip(), identity as u8);
        driver.measure_memory();
        if let Some(rom) = rom::read(&mut driver.registers, setup.ids) {
            driver.run_rom(&rom);
        }
        Some(driver)
    }

    pub fn description(&self) -> Description {
        self.description
    }

    fn run_rom(&mut self, rom: &Rom) {
        let Some(tables) = rom.tables() else {
            say!(self.registers, "the ROM has no table of start scripts");
            return;
        };
        let may_write = self.registers.may_write();
        let runs_scripts = may_write && self.description.chip() < FIRST_WITH_SIGNED_SCRIPTS;
        self.registers.allow_writes(runs_scripts);
        scripts::run(&mut self.registers, rom, tables.scripts);
        self.registers.allow_writes(may_write);
        self.measure_memory();
        let Some(program) = tables.power.and_then(|table| power::Program::find(rom, &table)) else {
            say!(self.registers, "the ROM has no start program for the power unit");
            return;
        };
        if may_write {
            if program.run(&mut self.registers, rom, tables.scripts) {
                self.check_engines();
            }
        } else {
            say!(self.registers, "the ROM has a start program; nvexec on the command line runs it");
        }
    }

    fn check_engines(&mut self) {
        let state = self.registers.read(START_STATE);
        self.description.has_started = state & HAS_STARTED != 0;
        self.measure_memory();
        if !self.description.has_started {
            say!(self.registers, "the start program ended, but the card has not started: {state:#010x}");
            return;
        }
        let engine = engines::find_copy_engine(&mut self.registers);
        let is_memory_ready =
            memory::check_window(&mut self.registers, self.memory_window, self.description.memory_mib);
        match engine {
            Some(engine) if is_memory_ready => channel::check(&mut self.registers, &engine, self.memory_window),
            Some(_) => {}
            None => say!(self.registers, "no copy engine with a run list of its own"),
        }
    }

    pub fn start_graphics(&mut self, files: &mut dyn Files) -> bool {
        let Some(firmware) = firmware::Firmware::load(files) else {
            say!(self.registers, "the firmware files are missing or damaged");
            return false;
        };
        security::load(&mut self.registers, firmware, self.memory_window) && security::start(&mut self.registers)
    }

    fn measure_memory(&mut self) {
        match memory::measure(&mut self.registers, self.description.chip()) {
            Some((mib, is_verified)) => {
                say!(self.registers, "{mib} MiB of video memory");
                if is_verified {
                    self.description.memory_mib = mib;
                }
            }
            None => say!(self.registers, "the video memory does not answer yet"),
        }
    }
}
