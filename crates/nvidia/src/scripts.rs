use core::time::Duration;

use crate::registers::{Registers, say};
use crate::rom::Rom;

const REGISTER_BYTES: u32 = 16 << 20;
/// The upper bits name a display output for the tool that wrote the script, and the lowest two are flags.
const REGISTER: u32 = 0x1FFF_FFFC;
const VGA: u32 = 0x60_1000;
const VGA_INDEX: u32 = 0x3D4;
const VGA_DATA: u32 = 0x3D5;
const VGA_ENABLE: u32 = 0x3C3;
const ENGINES: u32 = 0x00_0200;

const FIRST_SCRIPT: u32 = 0x00;
const CONDITIONS: u32 = 0x06;
const CONDITION_BYTES: u32 = 12;
const MOST_OPERATIONS: u32 = 4096;
const MOST_CALLS: u32 = 4;
const MOST_REPEATS: u32 = 8;
const CONDITION_TICK: Duration = Duration::from_millis(20);
const MOST_CONDITION_TICKS: u32 = 100;
const VGA_DELAY: Duration = Duration::from_micros(600);

const PINS: u32 = 0x36;
const PINS_SIGNATURE: u32 = 0x4EDC_BDCB;
const LINE: u32 = 0x00_D610;
const LINE_UPDATE: u32 = 0x00_D604;
const LINE_INPUT: u32 = 0x00_D740;
const MOST_LINES: u32 = 64;

enum End {
    Finished,
    Repeats { next: u32 },
    Stopped,
}

struct Interpreter<'a> {
    registers: &'a mut Registers,
    rom: &'a Rom,
    conditions: u32,
    is_active: bool,
    operations: u32,
    repeats: u32,
}

fn shift(value: u32, amount: u8) -> u32 {
    if amount < 0x80 {
        value.checked_shr(amount.into()).unwrap_or(0)
    } else {
        value.checked_shl(0x100 - u32::from(amount)).unwrap_or(0)
    }
}

impl Interpreter<'_> {
    fn read(&mut self, register: u32) -> u32 {
        match register & REGISTER {
            register if register < REGISTER_BYTES => self.registers.read(register),
            _ => 0,
        }
    }

    fn write(&mut self, register: u32, value: u32) {
        let register = register & REGISTER;
        if self.is_active && register < REGISTER_BYTES {
            self.registers.write(register, value);
        }
    }

    fn change(&mut self, register: u32, kept: u32, set: u32) {
        if self.is_active {
            let value = self.read(register);
            self.write(register, value & kept | set);
        }
    }

    fn write_vga(&mut self, port: u32, value: u8) {
        if self.is_active && self.registers.may_write() {
            self.registers.card.write_byte(VGA + port, value);
        }
    }

    fn holds(&mut self, condition: u8) -> bool {
        if self.conditions == 0 {
            return false;
        }
        let entry = self.conditions + u32::from(condition) * CONDITION_BYTES;
        let [register, mask, wanted] = [0, 4, 8].map(|offset| self.rom.word(entry + offset));
        self.read(register) & mask == wanted
    }

    fn wait_for(&mut self, condition: u8, ticks: u32) {
        for _ in 0..ticks.min(MOST_CONDITION_TICKS) {
            if self.holds(condition) {
                return;
            }
            self.registers.card.wait(CONDITION_TICK);
        }
        say!(self.registers, "condition {condition} of the start script did not come true");
        self.is_active = false;
    }

    fn change_port(&mut self, port: u32, kept: u8, set: u8) {
        if !self.is_active {
            return;
        }
        if port == VGA_ENABLE && set == 1 {
            self.change(0x61_4100, !0xF080_0000, 0x0080_0000);
            self.change(0x00_E18C, !0x0002_0000, 0x0002_0000);
            self.change(0x61_4900, !0xF080_0000, 0x0080_0000);
            self.change(ENGINES, !0x4000_0000, 0);
            self.registers.card.wait(VGA_DELAY);
        } else {
            let value = self.registers.card.read_byte(VGA + port);
            self.write_vga(port, value & kept | set);
        }
    }

    fn repeat(&mut self, body: u32, count: u8, calls: u32) -> Option<u32> {
        if self.repeats == MOST_REPEATS {
            return None;
        }
        self.repeats += 1;
        let end = (0..count).try_fold(body, |_, _| match self.run(body, calls) {
            End::Repeats { next } => Some(next),
            End::Finished | End::Stopped => None,
        });
        self.repeats -= 1;
        end
    }

    fn run(&mut self, mut at: u32, calls: u32) -> End {
        while at != 0 && at < self.rom.len() && self.operations < MOST_OPERATIONS {
            let rom = self.rom;
            let (byte, half, word) = (|offset| rom.byte(at + offset), rom.half(at + 1), |offset| rom.word(at + offset));
            self.operations += 1;
            at += match byte(0) {
                0x33 => match self.repeat(at + 2, byte(1), calls) {
                    Some(next) => next - at,
                    None => return End::Stopped,
                },
                0x36 => return End::Repeats { next: at + 1 },
                0x38 => {
                    self.is_active = !self.is_active;
                    1
                }
                0x4C => 4 + u32::from(byte(3)) * 3,
                0x53 => {
                    self.write_vga(VGA_INDEX, byte(1));
                    self.write_vga(VGA_DATA, byte(2));
                    3
                }
                0x56 => {
                    if self.is_active {
                        self.wait_for(byte(1), u32::from(byte(2)) * 50);
                    }
                    3
                }
                0x58 => {
                    let count = u32::from(byte(5));
                    (0..count).for_each(|index| self.write(word(1).wrapping_add(4 * index), word(6 + 4 * index)));
                    6 + 4 * count
                }
                0x5B => {
                    if calls < MOST_CALLS {
                        self.run(half, calls + 1);
                    }
                    3
                }
                0x5F => {
                    if self.is_active {
                        let value = shift(self.read(word(1)), byte(5)) & word(6) ^ word(10);
                        self.change(word(14), word(18), value);
                    }
                    22
                }
                0x69 => {
                    self.change_port(half, byte(3), byte(4));
                    5
                }
                0x6E => {
                    self.change(word(1), word(5), word(9));
                    13
                }
                0x71 => return End::Finished,
                0x72 => {
                    self.is_active = true;
                    1
                }
                0x74 => {
                    if self.is_active {
                        self.registers.card.wait(Duration::from_micros(half.into()));
                    }
                    3
                }
                0x75 => {
                    self.is_active &= self.holds(byte(1));
                    2
                }
                0x7A => {
                    let keeps_running = u32::from(word(1) == ENGINES);
                    self.write(word(1), word(5) | keeps_running);
                    9
                }
                0x8C | 0x8D => 1,
                0x8E => {
                    self.set_lines();
                    1
                }
                0x90 => {
                    if self.is_active {
                        let value = self.read(word(1));
                        self.write(word(5), value);
                    }
                    9
                }
                0x97 => {
                    if self.is_active {
                        let value = self.read(word(1));
                        self.write(word(1), value & word(5) | value.wrapping_add(word(9)) & !word(5));
                    }
                    13
                }
                0xA9 => {
                    self.set_lines();
                    2 + u32::from(byte(1))
                }
                unknown => {
                    say!(self.registers, "the start script has an unknown operation {unknown:#04x} at {at:#x}");
                    return End::Stopped;
                }
            };
        }
        End::Finished
    }

    fn set_lines(&mut self) {
        if self.is_active && set_lines(self.registers, self.rom).is_none() {
            say!(self.registers, "the ROM's list of input and output lines is not known");
        }
    }
}

struct Line {
    number: u32,
    is_used: bool,
    levels: [u32; 2],
}

impl Line {
    fn read(rom: &Rom, version: u8, at: u32) -> Self {
        let word = rom.word(at);
        let has_function = word >> 8 & 0xFF != 0xFF;
        let (number, is_used, levels) = match version {
            ..0x40 => (word & 0x1F, true, [word >> 11 & 3, word >> 13 & 3]),
            0x40 => (word & 0x1F, has_function, [word >> 27 & 3, word >> 29 & 3]),
            _ => {
                let more = u32::from(rom.byte(at + 4));
                (word & 0x3F, has_function, [more >> 4 & 3, more >> 6 & 3])
            }
        };
        Self { number, is_used, levels }
    }
}

fn set_lines(registers: &mut Registers, rom: &Rom) -> Option<()> {
    let pins = Some(rom.half(PINS)).filter(|&pins| pins != 0)?;
    let is_known =
        matches!(rom.byte(pins), 0x30..0x42) && rom.word(pins + 6) == PINS_SIGNATURE && rom.byte(pins + 1) >= 0x0C;
    let table = Some(rom.half(pins + 0x0A)).filter(|&table| is_known && table != 0)?;
    let [version, second, third, fourth] = [0, 1, 2, 3].map(|offset| rom.byte(table + offset));
    let (header, count, bytes) = match version {
        ..0x30 => (3, third, second),
        0x30..=0x41 => (second, third, fourth),
        _ => return None,
    };
    for index in 0..u32::from(count).min(MOST_LINES) {
        let at = table + u32::from(header) + index * u32::from(bytes);
        if at + 5 >= rom.len() {
            break;
        }
        let line = Line::read(rom, version, at);
        if line.is_used && registers.may_write() {
            set_line(registers, &line, rom.word(at));
        }
    }
    Some(())
}

fn set_line(registers: &mut Registers, line: &Line, word: u32) {
    let starts_high = word & 0x80 != 0;
    let level = line.levels[usize::from(starts_high)];
    let (is_input, is_on) = (level >> 1, level & 1);
    let register = LINE + line.number * 4;
    registers.change(register, 0x3000, (is_input ^ 1) << 13 | is_on << 12);
    registers.change(LINE_UPDATE, 1, 1);
    registers.change(register, 0xFF, word >> 16 & 0xFF);
    if let Some(input) = (word >> 24 & 0x1F).checked_sub(1) {
        registers.change(LINE_INPUT + input * 4, 0xFF, line.number);
    }
}

pub fn run(registers: &mut Registers, rom: &Rom, table: u32) {
    let scripts = rom.half(table + FIRST_SCRIPT);
    let script = if scripts == 0 { 0 } else { rom.half(scripts) };
    if script == 0 {
        say!(registers, "the ROM has no start script");
        return;
    }
    let conditions = rom.half(table + CONDITIONS);
    let mut interpreter = Interpreter { registers, rom, conditions, is_active: true, operations: 0, repeats: 0 };
    let end = interpreter.run(script, 0);
    let count = interpreter.operations;
    let result = if matches!(end, End::Finished) { "ended" } else { "stopped" };
    let effect = if registers.may_write() { "" } else { " without writing" };
    say!(registers, "the start script {result} after {count} operations{effect}");
}
