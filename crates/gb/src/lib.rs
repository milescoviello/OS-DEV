#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod cartridge;
mod cpu;
mod screen;

use alloc::boxed::Box;

use cartridge::Cartridge;
pub use cartridge::Refusal;
use cpu::{Bus, Cpu};
use screen::Screen;

pub const WIDTH: usize = 160;
pub const HEIGHT: usize = 144;

const CLOCKS_IN_A_FRAME: u32 = 70224;

const TIMER_INTERRUPT: u8 = 0x04;
const SERIAL_INTERRUPT: u8 = 0x08;
const BUTTON_INTERRUPT: u8 = 0x10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Button {
    Right,
    Left,
    Up,
    Down,
    A,
    B,
    Select,
    Start,
}

struct Timer {
    clocks: u16,
    count: u8,
    reload: u8,
    control: u8,
    has_overflowed: bool,
}

impl Timer {
    fn period(&self) -> Option<u32> {
        (self.control & 4 != 0).then_some([1024, 16, 64, 256][usize::from(self.control & 3)])
    }

    fn clocks_to_change(&self) -> u32 {
        const TO_RELOAD: u32 = 4;
        let to_overflow = |period| (0x100 - u32::from(self.count)) * period - u32::from(self.clocks) % period;
        if self.has_overflowed { TO_RELOAD } else { self.period().map_or(u32::MAX, to_overflow) }
    }

    fn pass(&mut self, clocks: u32) -> bool {
        let is_reloading = core::mem::take(&mut self.has_overflowed);
        if is_reloading {
            self.count = self.reload;
        }
        let steps = self.period().map_or(0, |period| (u32::from(self.clocks) % period + clocks) / period);
        self.clocks = self.clocks.wrapping_add(clocks as u16);
        self.step(steps as u8);
        is_reloading
    }

    fn step(&mut self, steps: u8) {
        let (count, has_overflowed) = self.count.overflowing_add(steps);
        (self.count, self.has_overflowed) = (count, self.has_overflowed | has_overflowed);
    }

    fn is_high(&self) -> bool {
        self.period().is_some_and(|period| u32::from(self.clocks) % period >= period / 2)
    }

    fn read(&self, register: u8) -> u8 {
        match register & 3 {
            0 => (self.clocks >> 8) as u8,
            1 => self.count,
            2 => self.reload,
            _ => self.control | 0xF8,
        }
    }

    /// The count follows one bit of the clock counter. It takes a step whenever that bit falls, also by a write.
    fn write(&mut self, register: u8, value: u8) {
        let was_high = self.is_high();
        match register & 3 {
            0 => self.clocks = 0,
            1 => (self.count, self.has_overflowed) = (value, false),
            2 => self.reload = value,
            _ => self.control = value & 7,
        }
        self.step((was_high && !self.is_high()).into());
    }
}

struct SpriteCopy {
    page: u8,
    done: u8,
}

struct Board {
    cartridge: Cartridge,
    screen: Screen,
    timer: Timer,
    ram: Box<[u8; 0x2000]>,
    high_ram: [u8; 0x80],
    sound: [u8; 0x30],
    requested: u8,
    enabled: u8,
    held: u8,
    asked_buttons: u8,
    serial: u8,
    serial_control: u8,
    serial_clocks: u32,
    copy: Option<SpriteCopy>,
    clocks: u32,
    owed: u32,
    clocks_to_change: u32,
}

impl Board {
    fn tick(&mut self) {
        self.owed += 4;
        if self.owed >= self.clocks_to_change {
            self.catch_up();
        }
        self.copy_sprite();
    }

    fn catch_up(&mut self) {
        let clocks = core::mem::take(&mut self.owed);
        if clocks == 0 {
            return;
        }
        self.clocks += clocks;
        self.requested |= self.screen.pass(clocks);
        if self.timer.pass(clocks) {
            self.requested |= TIMER_INTERRUPT;
        }
        self.cartridge.pass(clocks);
        if self.serial_clocks > 0 {
            self.serial_clocks -= clocks;
            if self.serial_clocks == 0 {
                // Nobody is at the other end of the cable.
                (self.serial, self.serial_control) = (0xFF, self.serial_control & 0x7F);
                self.requested |= SERIAL_INTERRUPT;
            }
        }
        self.find_next_change();
    }

    fn find_next_change(&mut self) {
        let serial = if self.serial_clocks > 0 { self.serial_clocks } else { CLOCKS_IN_A_FRAME };
        self.clocks_to_change = self.screen.clocks_to_change().min(self.timer.clocks_to_change()).min(serial);
    }

    fn copy_sprite(&mut self) {
        let Some(SpriteCopy { page, done }) = self.copy else { return };
        self.screen.sprites[usize::from(done)] = self.look(u16::from_be_bytes([page, done]));
        let done = done + 1;
        self.copy = (usize::from(done) < self.screen.sprites.len()).then_some(SpriteCopy { page, done });
    }

    fn buttons(&self) -> u8 {
        let asks = |bit: u8| self.asked_buttons & bit == 0;
        let directions = if asks(0x10) { self.held & 0x0F } else { 0 };
        let others = if asks(0x20) { self.held >> 4 } else { 0 };
        0xC0 | self.asked_buttons | !(directions | others) & 0x0F
    }

    fn look(&self, address: u16) -> u8 {
        let low = (address & 0x1FFF) as usize;
        match address {
            0..0x8000 => self.cartridge.read(address),
            0x8000..0xA000 => self.screen.memory[low],
            0xA000..0xC000 => self.cartridge.read_ram(address),
            0xC000..0xFE00 => self.ram[low],
            0xFE00..0xFEA0 if self.copy.is_none() => self.screen.sprites[usize::from(address & 0xFF)],
            0xFEA0..0xFF00 => 0,
            0xFF80..0xFFFF => self.high_ram[usize::from(address & 0x7F)],
            0xFFFF => self.enabled,
            0xFF00.. => self.read_register(address as u8),
            _ => 0xFF,
        }
    }

    fn read_register(&self, register: u8) -> u8 {
        match register {
            0x00 => self.buttons(),
            0x01 => self.serial,
            0x02 => self.serial_control | 0x7E,
            0x04..=0x07 => self.timer.read(register),
            0x0F => self.requested | 0xE0,
            0x10..=0x3F => self.sound[usize::from(register - 0x10)],
            0x40..=0x4B => self.screen.read(register),
            _ => 0xFF,
        }
    }

    fn write_register(&mut self, register: u8, value: u8) {
        match register {
            0x00 => self.asked_buttons = value & 0x30,
            0x01 => self.serial = value,
            0x02 => {
                self.serial_control = value;
                self.serial_clocks = if value & 0x81 == 0x81 { 4096 } else { 0 };
            }
            0x04..=0x07 => self.timer.write(register, value),
            0x0F => self.requested = value & 0x1F,
            0x10..=0x3F => self.sound[usize::from(register - 0x10)] = value,
            0x46 => self.copy = Some(SpriteCopy { page: value, done: 0 }),
            0x40..=0x4B => {
                self.screen.write(register, value);
                self.requested |= self.screen.status_interrupt();
            }
            _ => {}
        }
    }
}

impl Bus for Board {
    fn read(&mut self, address: u16) -> u8 {
        self.tick();
        if (0xFF00..0xFF80).contains(&address) {
            self.catch_up();
        }
        self.look(address)
    }

    fn write(&mut self, address: u16, value: u8) {
        self.tick();
        let low = (address & 0x1FFF) as usize;
        match address {
            0..0x8000 => {
                self.catch_up();
                self.cartridge.write(address, value);
            }
            0x8000..0xA000 => self.screen.memory[low] = value,
            0xA000..0xC000 => self.cartridge.write_ram(address, value),
            0xC000..0xFE00 => self.ram[low] = value,
            0xFE00..0xFEA0 => self.screen.sprites[usize::from(address & 0xFF)] = value,
            0xFEA0..0xFF00 => {}
            0xFF80..0xFFFF => self.high_ram[usize::from(address & 0x7F)] = value,
            0xFFFF => self.enabled = value,
            0xFF00.. => {
                self.catch_up();
                self.write_register(address as u8, value);
                self.find_next_change();
            }
        }
    }

    fn wait(&mut self) {
        self.tick();
    }

    fn sleep(&mut self) {
        if self.copy.is_none() {
            self.owed = self.clocks_to_change.saturating_sub(4);
        }
        self.tick();
    }

    fn waiting_interrupts(&self) -> u8 {
        self.requested & self.enabled & 0x1F
    }

    fn accept(&mut self, interrupt: u8) {
        self.requested &= !(1 << interrupt);
    }
}

pub struct Machine {
    cpu: Cpu,
    board: Board,
}

impl Machine {
    pub fn new(file: &[u8]) -> Result<Self, Refusal> {
        let timer = Timer { clocks: 0xABCC, count: 0, reload: 0, control: 0, has_overflowed: false };
        let board = Board {
            cartridge: Cartridge::new(file)?,
            screen: Screen::new(),
            timer,
            ram: Box::new([0; 0x2000]),
            high_ram: [0; 0x80],
            sound: [0; 0x30],
            requested: 0x01,
            enabled: 0,
            held: 0,
            asked_buttons: 0x30,
            serial: 0,
            serial_control: 0,
            serial_clocks: 0,
            copy: None,
            clocks: 0,
            owed: 0,
            clocks_to_change: 0,
        };
        Ok(Self { cpu: Cpu::new(), board })
    }

    pub fn hold(&mut self, button: Button, is_held: bool) {
        let bit = 1 << button as u8;
        if is_held && self.board.held & bit == 0 {
            self.board.requested |= BUTTON_INTERRUPT;
        }
        self.board.held = if is_held { self.board.held | bit } else { self.board.held & !bit };
    }

    /// Without a picture there is no end of a frame, but the time of one passes.
    pub fn run_frame(&mut self) {
        let frame = self.board.screen.frames;
        self.board.clocks = 0;
        while self.board.screen.frames == frame && (self.board.screen.is_on() || self.board.clocks < CLOCKS_IN_A_FRAME)
        {
            self.cpu.step(&mut self.board);
        }
    }

    pub fn pixels(&self) -> &[u32] {
        &self.board.screen.pixels
    }
}
