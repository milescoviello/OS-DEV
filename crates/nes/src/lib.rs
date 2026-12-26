#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod apu;
mod board;
mod cartridge;
mod cpu;
mod ppu;

use alloc::vec::Vec;

use apu::Apu;
use cartridge::Cartridge;
pub use cartridge::Refusal;
use cpu::{Bus, Cpu};
use ppu::Ppu;

pub const WIDTH: usize = 256;
pub const HEIGHT: usize = 240;

/// The buttons of a controller, in the order in which the console asks for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Button {
    A,
    B,
    Select,
    Start,
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Default)]
struct Controller {
    held: u8,
    shifted: u8,
}

struct Board {
    ram: [u8; 0x800],
    ppu: Ppu,
    apu: Apu,
    cartridge: Cartridge,
    controllers: [Controller; 2],
    is_reading_buttons: bool,
    last_on_bus: u8,
    owed_dots: u32,
    dots_to_change: u32,
    had_nmi: bool,
    has_nmi: bool,
    has_irq: bool,
    is_odd: bool,
}

pub struct Machine {
    cpu: Cpu,
    board: Board,
}

impl Board {
    /// The processor looks at its interrupt lines at the end of a cycle, one dot after its access to memory. What an
    /// instruction finds after its last cycle is therefore from the end of the one before.
    fn tick(&mut self) {
        self.owed_dots += 1;
        if self.owed_dots >= self.dots_to_change {
            self.draw_owed_dots();
        }
        let wants_nmi = self.ppu.wants_nmi();
        self.has_nmi |= wants_nmi && !self.had_nmi;
        self.had_nmi = wants_nmi;
        self.has_irq = self.apu.wants_irq() || self.cartridge.has_irq();
        self.apu.tick();
        self.cartridge.tick();
        self.owed_dots += 2;
        self.is_odd = !self.is_odd;
    }

    fn draw_owed_dots(&mut self) {
        self.ppu.run(core::mem::take(&mut self.owed_dots), &mut self.cartridge);
        self.dots_to_change = if self.cartridge.sees_addresses() { 0 } else { self.ppu.dots_to_change() };
    }

    fn look(&mut self, address: u16) -> u8 {
        match address {
            0..0x2000 => self.ram[usize::from(address & 0x7FF)],
            0x2000..0x4000 => {
                self.draw_owed_dots();
                self.ppu.read(address, &mut self.cartridge)
            }
            0x4015 => self.apu.read_status() | self.last_on_bus & 0x20,
            0x4016 | 0x4017 => {
                let controller = &mut self.controllers[usize::from(address & 1)];
                if self.is_reading_buttons {
                    controller.shifted = controller.held;
                }
                let button = controller.shifted & 1;
                controller.shifted = controller.shifted >> 1 | 0x80;
                button | 0x40
            }
            _ => self.cartridge.read(address).unwrap_or(self.last_on_bus),
        }
    }

    /// The sound unit stops the processor for four cycles to fetch the next piece of a recording.
    fn fetch_sound(&mut self) {
        if let Some(address) = self.apu.wanted_address() {
            (0..4).for_each(|_| self.tick());
            let value = self.cartridge.read(address).unwrap_or(0);
            self.apu.give(value);
        }
    }

    fn copy_sprites(&mut self, page: u8) {
        (0..1 + u8::from(self.is_odd)).for_each(|_| self.tick());
        for low in 0..=u8::MAX {
            let value = self.read(u16::from_le_bytes([low, page]));
            self.tick();
            self.draw_owed_dots();
            self.ppu.write_sprite(value);
        }
    }
}

impl Bus for Board {
    fn read(&mut self, address: u16) -> u8 {
        self.fetch_sound();
        self.tick();
        self.last_on_bus = self.look(address);
        self.last_on_bus
    }

    fn write(&mut self, address: u16, value: u8) {
        self.tick();
        self.last_on_bus = value;
        match address {
            0..0x2000 => self.ram[usize::from(address & 0x7FF)] = value,
            0x2000..0x4000 => {
                self.draw_owed_dots();
                self.ppu.write(address, value, &mut self.cartridge);
            }
            0x4014 => self.copy_sprites(value),
            0x4016 => {
                self.is_reading_buttons = value & 1 != 0;
                if self.is_reading_buttons {
                    self.controllers.iter_mut().for_each(|controller| controller.shifted = controller.held);
                }
            }
            0x4000..=0x4017 => self.apu.write(address, value),
            _ => {
                self.draw_owed_dots();
                self.cartridge.write(address, value);
            }
        }
    }

    fn take_nmi(&mut self) -> bool {
        core::mem::take(&mut self.has_nmi)
    }

    fn has_irq(&self) -> bool {
        self.has_irq
    }
}

impl Machine {
    pub fn new(file: &[u8], samples_per_second: u32) -> Result<Self, Refusal> {
        let mut board = Board {
            ram: [0; 0x800],
            ppu: Ppu::new(),
            apu: Apu::new(samples_per_second),
            cartridge: Cartridge::new(file)?,
            controllers: [Controller::default(); 2],
            is_reading_buttons: false,
            last_on_bus: 0,
            owed_dots: 0,
            dots_to_change: 0,
            had_nmi: false,
            has_nmi: false,
            has_irq: false,
            is_odd: false,
        };
        Ok(Self { cpu: Cpu::start(&mut board), board })
    }

    pub fn restart(&mut self) {
        self.board.apu.restart();
        self.board.ppu.restart();
        self.cpu.restart(&mut self.board);
    }

    pub fn hold(&mut self, player: usize, button: Button, is_held: bool) {
        let Some(controller) = self.board.controllers.get_mut(player) else { return };
        let bit = 1 << button as u8;
        controller.held = if is_held { controller.held | bit } else { controller.held & !bit };
    }

    pub fn run_frame(&mut self) {
        let frame = self.board.ppu.frames;
        while self.board.ppu.frames == frame {
            self.cpu.step(&mut self.board);
        }
    }

    pub fn pixels(&self) -> &[u32] {
        &self.board.ppu.pixels
    }

    pub fn take_samples(&mut self, out: &mut Vec<i16>) {
        out.append(&mut self.board.apu.samples);
    }
}
