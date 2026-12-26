/// Every access takes one cycle, so an instruction takes as long as it has accesses. The useless ones are made, too.
pub trait Bus {
    fn read(&mut self, address: u16) -> u8;
    fn write(&mut self, address: u16, value: u8);
    fn take_nmi(&mut self) -> bool;
    fn has_irq(&self) -> bool;
}

const CARRY: u8 = 0x01;
const ZERO: u8 = 0x02;
const NO_INTERRUPTS: u8 = 0x04;
const DECIMAL: u8 = 0x08;
const BREAK: u8 = 0x10;
const ALWAYS: u8 = 0x20;
const OVERFLOW: u8 = 0x40;
const NEGATIVE: u8 = 0x80;

const NMI: u16 = 0xFFFA;
const RESET: u16 = 0xFFFC;
const IRQ: u16 = 0xFFFE;
const STACK: u16 = 0x0100;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Read,
    Change,
}

pub struct Cpu {
    a: u8,
    x: u8,
    y: u8,
    s: u8,
    pc: u16,
    flags: u8,
    is_stopped: bool,
    is_masked: bool,
}

impl Cpu {
    pub fn start(bus: &mut impl Bus) -> Self {
        let mut cpu = Self {
            a: 0,
            x: 0,
            y: 0,
            s: 0xFD,
            pc: 0,
            flags: NO_INTERRUPTS | ALWAYS,
            is_stopped: false,
            is_masked: true,
        };
        cpu.pc = cpu.word(bus, RESET);
        cpu
    }

    pub fn restart(&mut self, bus: &mut impl Bus) {
        self.s = self.s.wrapping_sub(3);
        self.flags |= NO_INTERRUPTS;
        self.is_stopped = false;
        self.pc = self.word(bus, RESET);
    }

    fn word(&self, bus: &mut impl Bus, address: u16) -> u16 {
        u16::from_le_bytes([bus.read(address), bus.read(address.wrapping_add(1))])
    }

    fn next(&mut self, bus: &mut impl Bus) -> u8 {
        let value = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        value
    }

    fn next_word(&mut self, bus: &mut impl Bus) -> u16 {
        u16::from_le_bytes([self.next(bus), self.next(bus)])
    }

    fn push(&mut self, bus: &mut impl Bus, value: u8) {
        bus.write(STACK | u16::from(self.s), value);
        self.s = self.s.wrapping_sub(1);
    }

    fn pop(&mut self, bus: &mut impl Bus) -> u8 {
        self.s = self.s.wrapping_add(1);
        bus.read(STACK | u16::from(self.s))
    }

    fn push_pc(&mut self, bus: &mut impl Bus) {
        let [low, high] = self.pc.to_le_bytes();
        self.push(bus, high);
        self.push(bus, low);
    }

    fn set(&mut self, flag: u8, is_set: bool) {
        self.flags = if is_set { self.flags | flag } else { self.flags & !flag };
    }

    fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }

    fn show(&mut self, value: u8) -> u8 {
        self.set(ZERO, value == 0);
        self.set(NEGATIVE, value & 0x80 != 0);
        value
    }

    fn interrupt(&mut self, bus: &mut impl Bus, vector: u16, extra: u8) {
        self.push_pc(bus);
        self.push(bus, self.flags & !BREAK | ALWAYS | extra);
        // An NMI that arrives until now takes the place of the interrupt that has begun.
        let vector = if bus.take_nmi() { NMI } else { vector };
        self.flags |= NO_INTERRUPTS;
        self.pc = self.word(bus, vector);
    }

    pub fn step(&mut self, bus: &mut impl Bus) {
        if self.is_stopped {
            bus.read(self.pc);
            return;
        }
        let vector = match (bus.take_nmi(), bus.has_irq() && !self.is_masked) {
            (true, _) => Some(NMI),
            (false, true) => Some(IRQ),
            _ => None,
        };
        if let Some(vector) = vector {
            bus.read(self.pc);
            bus.read(self.pc);
            self.is_masked = true;
            return self.interrupt(bus, vector, 0);
        }
        let code = self.next(bus);
        let was_masked = self.has(NO_INTERRUPTS);
        if !self.run_single(bus, code) {
            self.run_regular(bus, code);
        }
        // CLI, SEI and PLP change the flag in their last cycle, when it is already decided what comes next.
        self.is_masked = if matches!(code, 0x28 | 0x58 | 0x78) { was_masked } else { self.has(NO_INTERRUPTS) };
    }

    fn run_single(&mut self, bus: &mut impl Bus, code: u8) -> bool {
        match code {
            0x00 => {
                self.next(bus);
                self.interrupt(bus, IRQ, BREAK);
            }
            0x20 => {
                let low = self.next(bus);
                bus.read(STACK | u16::from(self.s));
                self.push_pc(bus);
                self.pc = u16::from_le_bytes([low, bus.read(self.pc)]);
            }
            0x40 => {
                bus.read(self.pc);
                bus.read(STACK | u16::from(self.s));
                self.flags = self.pop(bus) & !BREAK | ALWAYS;
                self.pc = u16::from_le_bytes([self.pop(bus), self.pop(bus)]);
            }
            0x60 => {
                bus.read(self.pc);
                bus.read(STACK | u16::from(self.s));
                self.pc = u16::from_le_bytes([self.pop(bus), self.pop(bus)]);
                self.next(bus);
            }
            0x4C => self.pc = self.next_word(bus),
            0x6C => {
                let from = self.next_word(bus);
                let low = bus.read(from);
                // The high byte never comes from the next page.
                self.pc = u16::from_le_bytes([low, bus.read(from & 0xFF00 | from.wrapping_add(1) & 0xFF)]);
            }
            0x08 | 0x48 => {
                bus.read(self.pc);
                let value = if code == 0x08 { self.flags | BREAK | ALWAYS } else { self.a };
                self.push(bus, value);
            }
            0x28 | 0x68 => {
                bus.read(self.pc);
                bus.read(STACK | u16::from(self.s));
                let value = self.pop(bus);
                if code == 0x28 { self.flags = value & !BREAK | ALWAYS } else { self.a = self.show(value) }
            }
            0x10 | 0x30 | 0x50 | 0x70 | 0x90 | 0xB0 | 0xD0 | 0xF0 => {
                let flag = [NEGATIVE, OVERFLOW, CARRY, ZERO][usize::from(code >> 6)];
                self.branch(bus, self.has(flag) == (code & 0x20 != 0));
            }
            0x02 | 0x12 | 0x22 | 0x32 | 0x42 | 0x52 | 0x62 | 0x72 | 0x92 | 0xB2 | 0xD2 | 0xF2 => self.is_stopped = true,
            _ => return self.run_implied(bus, code),
        }
        true
    }

    fn branch(&mut self, bus: &mut impl Bus, is_taken: bool) {
        let distance = self.next(bus).cast_signed();
        if !is_taken {
            return;
        }
        bus.read(self.pc);
        let to = self.pc.wrapping_add_signed(distance.into());
        if to & 0xFF00 != self.pc & 0xFF00 {
            bus.read(self.pc & 0xFF00 | to & 0xFF);
        }
        self.pc = to;
    }

    fn run_implied(&mut self, bus: &mut impl Bus, code: u8) -> bool {
        match code {
            0x18 | 0x38 => self.set(CARRY, code == 0x38),
            0x58 | 0x78 => self.set(NO_INTERRUPTS, code == 0x78),
            0xD8 | 0xF8 => self.set(DECIMAL, code == 0xF8),
            0xB8 => self.set(OVERFLOW, false),
            0xAA => self.x = self.show(self.a),
            0x8A => self.a = self.show(self.x),
            0xA8 => self.y = self.show(self.a),
            0x98 => self.a = self.show(self.y),
            0xBA => self.x = self.show(self.s),
            0x9A => self.s = self.x,
            0xCA => self.x = self.show(self.x.wrapping_sub(1)),
            0x88 => self.y = self.show(self.y.wrapping_sub(1)),
            0xE8 => self.x = self.show(self.x.wrapping_add(1)),
            0xC8 => self.y = self.show(self.y.wrapping_add(1)),
            0x0A | 0x2A | 0x4A | 0x6A => self.a = self.shift(code >> 5, self.a),
            0xEA | 0x1A | 0x3A | 0x5A | 0x7A | 0xDA | 0xFA => {}
            _ => return false,
        }
        bus.read(self.pc);
        true
    }

    fn indexed(&self, bus: &mut impl Bus, base: u16, index: u8, how: Use) -> u16 {
        let address = base.wrapping_add(index.into());
        if how == Use::Change || address & 0xFF00 != base & 0xFF00 {
            bus.read(base & 0xFF00 | address & 0xFF);
        }
        address
    }

    fn zero_page_word(&self, bus: &mut impl Bus, at: u8) -> u16 {
        u16::from_le_bytes([bus.read(at.into()), bus.read(at.wrapping_add(1).into())])
    }

    /// The low bits of the code choose a group of operations, the middle ones how the operand is found.
    fn address(&mut self, bus: &mut impl Bus, code: u8, how: Use) -> u16 {
        let is_even = code & 1 == 0;
        let uses_y = matches!(code & 0xC2, 0x82) && code & 0x01 == 0 || matches!(code & 0xC3, 0x83);
        match code >> 2 & 7 {
            0 if is_even => self.immediate(),
            0 => {
                let at = self.next(bus);
                bus.read(at.into());
                self.zero_page_word(bus, at.wrapping_add(self.x))
            }
            1 => self.next(bus).into(),
            2 => self.immediate(),
            3 => self.next_word(bus),
            4 => {
                let at = self.next(bus);
                let base = self.zero_page_word(bus, at);
                self.indexed(bus, base, self.y, how)
            }
            5 => {
                let at = self.next(bus);
                bus.read(at.into());
                at.wrapping_add(if uses_y { self.y } else { self.x }).into()
            }
            6 => {
                let base = self.next_word(bus);
                self.indexed(bus, base, self.y, how)
            }
            _ => {
                let base = self.next_word(bus);
                self.indexed(bus, base, if uses_y { self.y } else { self.x }, how)
            }
        }
    }

    fn immediate(&mut self) -> u16 {
        let at = self.pc;
        self.pc = self.pc.wrapping_add(1);
        at
    }

    fn run_regular(&mut self, bus: &mut impl Bus, code: u8) {
        let operation = code >> 5;
        match (code & 3, operation) {
            (1, 4) => {
                let address = self.address(bus, code, Use::Change);
                // 89 would store into the program. It only reads.
                if code == 0x89 { drop_read(bus, address) } else { bus.write(address, self.a) }
            }
            (1, _) => {
                let value = self.operand(bus, code);
                self.combine(operation, value);
            }
            (2, 4) if code != 0x82 && code != 0x9E => {
                let address = self.address(bus, code, Use::Change);
                bus.write(address, self.x);
            }
            (2, 5) => {
                let value = self.operand(bus, code);
                self.x = self.show(value);
            }
            (2, _) if matches!(code, 0x82 | 0xC2 | 0xE2) => _ = self.operand(bus, code),
            (2, _) if code != 0x9E => _ = self.change(bus, code),
            (0, _) => self.run_index_group(bus, code, operation),
            _ => self.run_undocumented(bus, code, operation),
        }
    }

    fn operand(&mut self, bus: &mut impl Bus, code: u8) -> u8 {
        let address = self.address(bus, code, Use::Read);
        bus.read(address)
    }

    fn run_index_group(&mut self, bus: &mut impl Bus, code: u8, operation: u8) {
        match operation {
            4 if code != 0x80 && code != 0x9C => {
                let address = self.address(bus, code, Use::Change);
                bus.write(address, self.y);
            }
            4 if code == 0x9C => self.store_with_high(bus, self.y, self.x),
            5 => {
                let value = self.operand(bus, code);
                self.y = self.show(value);
            }
            1 if matches!(code, 0x24 | 0x2C) => {
                let value = self.operand(bus, code);
                self.set(ZERO, value & self.a == 0);
                self.set(OVERFLOW, value & 0x40 != 0);
                self.set(NEGATIVE, value & 0x80 != 0);
            }
            6 | 7 if matches!(code >> 2 & 7, 0 | 1 | 3) => {
                let value = self.operand(bus, code);
                self.compare(if operation == 6 { self.y } else { self.x }, value);
            }
            _ => _ = self.operand(bus, code),
        }
    }

    fn combine(&mut self, operation: u8, value: u8) {
        match operation {
            0 => self.a = self.show(self.a | value),
            1 => self.a = self.show(self.a & value),
            2 => self.a = self.show(self.a ^ value),
            3 => self.add(value),
            5 => self.a = self.show(value),
            6 => self.compare(self.a, value),
            _ => self.add(!value),
        }
    }

    /// The processor has decimal numbers switched off for good.
    fn add(&mut self, value: u8) {
        let sum = u16::from(self.a) + u16::from(value) + u16::from(self.flags & CARRY);
        let result = sum as u8;
        self.set(CARRY, sum > 0xFF);
        self.set(OVERFLOW, (self.a ^ result) & (value ^ result) & 0x80 != 0);
        self.a = self.show(result);
    }

    fn compare(&mut self, register: u8, value: u8) {
        self.set(CARRY, register >= value);
        self.show(register.wrapping_sub(value));
    }

    fn shift(&mut self, operation: u8, value: u8) -> u8 {
        let carry = self.flags & CARRY;
        let (result, lost) = match operation {
            0 => (value << 1, value >> 7),
            1 => (value << 1 | carry, value >> 7),
            2 => (value >> 1, value & 1),
            _ => (value >> 1 | carry << 7, value & 1),
        };
        self.set(CARRY, lost != 0);
        self.show(result)
    }

    fn change(&mut self, bus: &mut impl Bus, code: u8) -> u8 {
        let address = self.address(bus, code, Use::Change);
        let value = bus.read(address);
        bus.write(address, value);
        let changed = match code >> 5 {
            6 => self.show(value.wrapping_sub(1)),
            7 => self.show(value.wrapping_add(1)),
            operation => self.shift(operation, value),
        };
        bus.write(address, changed);
        changed
    }

    fn run_undocumented(&mut self, bus: &mut impl Bus, code: u8, operation: u8) {
        match code {
            0x0B | 0x2B => {
                let value = self.operand(bus, code);
                self.a = self.show(self.a & value);
                self.set(CARRY, self.a & 0x80 != 0);
            }
            0x4B => {
                let value = self.operand(bus, code);
                self.a = self.shift(2, self.a & value);
            }
            0x6B => {
                let value = self.operand(bus, code);
                self.a = self.shift(3, self.a & value);
                self.set(CARRY, self.a & 0x40 != 0);
                self.set(OVERFLOW, (self.a >> 6 ^ self.a >> 5) & 1 != 0);
            }
            0x8B => {
                let value = self.operand(bus, code);
                self.a = self.show(self.x & value);
            }
            0xCB => {
                let value = self.operand(bus, code);
                let both = self.a & self.x;
                self.set(CARRY, both >= value);
                self.x = self.show(both.wrapping_sub(value));
            }
            0xBB => {
                let value = self.operand(bus, code) & self.s;
                self.s = value;
                (self.a, self.x) = (value, self.show(value));
            }
            0x9E => self.store_with_high(bus, self.x, self.y),
            0x9F | 0x93 | 0x9B => {
                let address = self.address(bus, code, Use::Change);
                let both = self.a & self.x;
                if code == 0x9B {
                    self.s = both;
                }
                bus.write(address, both & ((address >> 8) as u8).wrapping_add(1));
            }
            _ if operation == 4 => {
                let address = self.address(bus, code, Use::Change);
                bus.write(address, self.a & self.x);
            }
            _ if operation == 5 => {
                let value = self.operand(bus, code);
                (self.a, self.x) = (value, self.show(value));
            }
            0xEB => {
                let value = self.operand(bus, code);
                self.add(!value);
            }
            _ => {
                let changed = self.change(bus, code);
                self.combine(operation, changed);
            }
        }
    }

    fn store_with_high(&mut self, bus: &mut impl Bus, value: u8, index: u8) {
        let base = self.next_word(bus);
        let [low, high] = self.indexed(bus, base, index, Use::Change).to_le_bytes();
        let value = value & ((base >> 8) as u8).wrapping_add(1);
        let high = if u16::from(high) == base >> 8 { high } else { value };
        bus.write(u16::from_le_bytes([low, high]), value);
    }
}

fn drop_read(bus: &mut impl Bus, address: u16) {
    bus.read(address);
}
