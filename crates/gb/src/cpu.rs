pub trait Bus {
    fn read(&mut self, address: u16) -> u8;
    fn write(&mut self, address: u16, value: u8);
    fn wait(&mut self);
    fn sleep(&mut self);
    fn waiting_interrupts(&self) -> u8;
    fn accept(&mut self, interrupt: u8);
}

const ZERO: u8 = 0x80;
const WAS_SUBTRACTED: u8 = 0x40;
const HALF_CARRY: u8 = 0x20;
const CARRY: u8 = 0x10;

const C: usize = 1;
const H: usize = 4;
const L: usize = 5;
/// The instructions use number 6 for the byte at HL, which leaves its place to the flags.
const FLAGS: usize = 6;
const AT_HL: u8 = 6;
const A: usize = 7;

const IO: u16 = 0xFF00;

#[derive(PartialEq, Eq)]
enum State {
    Running,
    Halted,
    Stuck,
}

pub struct Cpu {
    registers: [u8; 8],
    sp: u16,
    pc: u16,
    accepts_interrupts: bool,
    accepts_soon: bool,
    stays_at_pc: bool,
    state: State,
}

impl Cpu {
    /// The registers hold what the start program of the console leaves in them.
    pub fn new() -> Self {
        Self {
            registers: [0x00, 0x13, 0x00, 0xD8, 0x01, 0x4D, 0xB0, 0x01],
            sp: 0xFFFE,
            pc: 0x0100,
            accepts_interrupts: false,
            accepts_soon: false,
            stays_at_pc: false,
            state: State::Running,
        }
    }

    fn next(&mut self, bus: &mut impl Bus) -> u8 {
        let value = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(u16::from(!core::mem::take(&mut self.stays_at_pc)));
        value
    }

    fn next_word(&mut self, bus: &mut impl Bus) -> u16 {
        u16::from_le_bytes([self.next(bus), self.next(bus)])
    }

    fn pair(&self, number: usize) -> u16 {
        if number == 3 { self.sp } else { self.word_at(number * 2, number * 2 + 1) }
    }

    fn set_pair(&mut self, number: usize, value: u16) {
        if number == 3 { self.sp = value } else { self.set_word_at(number * 2, number * 2 + 1, value) }
    }

    fn word_at(&self, high: usize, low: usize) -> u16 {
        u16::from_be_bytes([self.registers[high], self.registers[low]])
    }

    fn set_word_at(&mut self, high: usize, low: usize, value: u16) {
        [self.registers[high], self.registers[low]] = value.to_be_bytes();
    }

    fn hl(&self) -> u16 {
        self.word_at(H, L)
    }

    fn get(&mut self, bus: &mut impl Bus, number: u8) -> u8 {
        if number == AT_HL { bus.read(self.hl()) } else { self.registers[usize::from(number)] }
    }

    fn put(&mut self, bus: &mut impl Bus, number: u8, value: u8) {
        if number == AT_HL { bus.write(self.hl(), value) } else { self.registers[usize::from(number)] = value }
    }

    fn has(&self, flag: u8) -> bool {
        self.registers[FLAGS] & flag != 0
    }

    fn flag(&mut self, is_zero: bool, was_subtracted: bool, half: bool, carry: bool) {
        self.registers[FLAGS] =
            u8::from(is_zero) << 7 | u8::from(was_subtracted) << 6 | u8::from(half) << 5 | u8::from(carry) << 4;
    }

    fn applies(&self, condition: u8) -> bool {
        self.has(if condition & 2 == 0 { ZERO } else { CARRY }) == (condition & 1 != 0)
    }

    fn push(&mut self, bus: &mut impl Bus, value: u16) {
        for byte in value.to_be_bytes() {
            self.sp = self.sp.wrapping_sub(1);
            bus.write(self.sp, byte);
        }
    }

    fn pop(&mut self, bus: &mut impl Bus) -> u16 {
        let bytes = [0; 2].map(|_: u8| {
            let value = bus.read(self.sp);
            self.sp = self.sp.wrapping_add(1);
            value
        });
        u16::from_le_bytes(bytes)
    }

    pub fn step(&mut self, bus: &mut impl Bus) {
        if self.state == State::Halted && bus.waiting_interrupts() != 0 {
            self.state = State::Running;
        }
        if self.state != State::Running {
            return bus.sleep();
        }
        if self.accepts_interrupts && bus.waiting_interrupts() != 0 {
            return self.interrupt(bus);
        }
        self.accepts_interrupts |= core::mem::take(&mut self.accepts_soon);
        let code = self.next(bus);
        let (y, z) = (code >> 3 & 7, code & 7);
        match code >> 6 {
            0 => self.run_first_quarter(bus, y, z),
            1 if code == 0x76 => self.halt(bus),
            1 => {
                let value = self.get(bus, z);
                self.put(bus, y, value);
            }
            2 => {
                let value = self.get(bus, z);
                self.combine(y, value);
            }
            _ => self.run_last_quarter(bus, y, z),
        }
    }

    /// The upper half of the address is stored before it is decided which interrupt it will be.
    fn interrupt(&mut self, bus: &mut impl Bus) {
        self.accepts_interrupts = false;
        bus.wait();
        bus.wait();
        let [high, low] = self.pc.to_be_bytes();
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, high);
        let waiting = bus.waiting_interrupts();
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, low);
        self.pc = 0;
        if waiting != 0 {
            let number = waiting.trailing_zeros() as u8;
            bus.accept(number);
            self.pc = 0x40 + u16::from(number) * 8;
        }
        bus.wait();
    }

    /// With interrupts off and one waiting the processor does not halt, and reads the next byte twice.
    fn halt(&mut self, bus: &mut impl Bus) {
        if !self.accepts_interrupts && bus.waiting_interrupts() != 0 {
            self.stays_at_pc = true;
        } else {
            self.state = State::Halted;
        }
    }

    fn run_first_quarter(&mut self, bus: &mut impl Bus, y: u8, z: u8) {
        let (pair, is_odd) = (usize::from(y >> 1), y & 1 != 0);
        match (z, is_odd) {
            (0, _) => self.run_jump_group(bus, y),
            (1, false) => {
                let value = self.next_word(bus);
                self.set_pair(pair, value);
            }
            (1, true) => {
                let (hl, value) = (self.hl(), self.pair(pair));
                let sum = hl.wrapping_add(value);
                self.flag(self.has(ZERO), false, (hl & 0xFFF) + (value & 0xFFF) > 0xFFF, sum < hl);
                self.set_word_at(H, L, sum);
                bus.wait();
            }
            (2, _) => {
                let address = if pair < 2 { self.pair(pair) } else { self.hl() };
                if is_odd {
                    self.registers[A] = bus.read(address);
                } else {
                    bus.write(address, self.registers[A]);
                }
                match pair {
                    2 => self.set_word_at(H, L, address.wrapping_add(1)),
                    3 => self.set_word_at(H, L, address.wrapping_sub(1)),
                    _ => {}
                }
            }
            (3, _) => {
                let value = self.pair(pair);
                self.set_pair(pair, if is_odd { value.wrapping_sub(1) } else { value.wrapping_add(1) });
                bus.wait();
            }
            (4 | 5, _) => {
                let old = self.get(bus, y);
                let value = if z == 4 { old.wrapping_add(1) } else { old.wrapping_sub(1) };
                let half = if z == 4 { value & 0xF == 0 } else { old & 0xF == 0 };
                self.flag(value == 0, z == 5, half, self.has(CARRY));
                self.put(bus, y, value);
            }
            (6, _) => {
                let value = self.next(bus);
                self.put(bus, y, value);
            }
            _ => self.change_a(y),
        }
    }

    fn run_jump_group(&mut self, bus: &mut impl Bus, y: u8) {
        match y {
            0 => {}
            1 => {
                let address = self.next_word(bus);
                let [low, high] = self.sp.to_le_bytes();
                bus.write(address, low);
                bus.write(address.wrapping_add(1), high);
            }
            2 => _ = self.next(bus),
            _ => {
                let distance = self.next(bus).cast_signed();
                if y == 3 || self.applies(y & 3) {
                    self.pc = self.pc.wrapping_add_signed(distance.into());
                    bus.wait();
                }
            }
        }
    }

    fn change_a(&mut self, y: u8) {
        match y {
            0..=3 => {
                self.registers[A] = self.shift(y, self.registers[A]);
                self.registers[FLAGS] &= !ZERO;
            }
            4 => self.make_decimal(),
            5 => {
                self.registers[A] = !self.registers[A];
                self.registers[FLAGS] |= WAS_SUBTRACTED | HALF_CARRY;
            }
            _ => self.flag(self.has(ZERO), false, false, y == 6 || !self.has(CARRY)),
        }
    }

    fn make_decimal(&mut self) {
        let (a, was_subtracted) = (self.registers[A], self.has(WAS_SUBTRACTED));
        let is_high = self.has(CARRY) || !was_subtracted && a > 0x99;
        let is_low = self.has(HALF_CARRY) || !was_subtracted && a & 0xF > 9;
        let change = if is_high { 0x60 } else { 0 } | if is_low { 0x06 } else { 0 };
        let a = if was_subtracted { a.wrapping_sub(change) } else { a.wrapping_add(change) };
        self.registers[A] = a;
        self.flag(a == 0, was_subtracted, false, is_high);
    }

    fn combine(&mut self, operation: u8, value: u8) {
        let a = self.registers[A];
        let carry = u8::from(self.has(CARRY) && matches!(operation, 1 | 3));
        let result = match operation {
            0 | 1 => {
                let sum = u16::from(a) + u16::from(value) + u16::from(carry);
                self.flag(sum as u8 == 0, false, (a & 0xF) + (value & 0xF) + carry > 0xF, sum > 0xFF);
                sum as u8
            }
            2 | 3 | 7 => {
                let result = a.wrapping_sub(value).wrapping_sub(carry);
                let is_borrowed = u16::from(a) < u16::from(value) + u16::from(carry);
                self.flag(result == 0, true, a & 0xF < (value & 0xF) + carry, is_borrowed);
                if operation == 7 { a } else { result }
            }
            _ => {
                let result = match operation {
                    4 => a & value,
                    5 => a ^ value,
                    _ => a | value,
                };
                self.flag(result == 0, false, operation == 4, false);
                result
            }
        };
        self.registers[A] = result;
    }

    fn shift(&mut self, operation: u8, value: u8) -> u8 {
        let carry = u8::from(self.has(CARRY));
        let (result, lost) = match operation {
            0 => (value.rotate_left(1), value >> 7),
            1 => (value.rotate_right(1), value & 1),
            2 => (value << 1 | carry, value >> 7),
            3 => (value >> 1 | carry << 7, value & 1),
            4 => (value << 1, value >> 7),
            5 => (value >> 1 | value & 0x80, value & 1),
            6 => (value.rotate_left(4), 0),
            _ => (value >> 1, value & 1),
        };
        self.flag(result == 0, false, false, lost != 0);
        result
    }

    fn run_bit_group(&mut self, bus: &mut impl Bus) {
        let code = self.next(bus);
        let (y, z) = (code >> 3 & 7, code & 7);
        let value = self.get(bus, z);
        let changed = match code >> 6 {
            0 => self.shift(y, value),
            1 => return self.flag(value >> y & 1 == 0, false, true, self.has(CARRY)),
            2 => value & !(1 << y),
            _ => value | 1 << y,
        };
        self.put(bus, z, changed);
    }

    fn sp_and_next(&mut self, bus: &mut impl Bus) -> u16 {
        let distance = self.next(bus);
        let [low, _] = self.sp.to_le_bytes();
        self.flag(false, false, (low & 0xF) + (distance & 0xF) > 0xF, low.checked_add(distance).is_none());
        bus.wait();
        self.sp.wrapping_add_signed(distance.cast_signed().into())
    }

    fn call(&mut self, bus: &mut impl Bus, address: u16) {
        bus.wait();
        self.push(bus, self.pc);
        self.pc = address;
    }

    fn run_last_quarter(&mut self, bus: &mut impl Bus, y: u8, z: u8) {
        match (z, y) {
            (0, 0..=3) => {
                bus.wait();
                if self.applies(y) {
                    self.pc = self.pop(bus);
                    bus.wait();
                }
            }
            (0, 4) => {
                let address = IO | u16::from(self.next(bus));
                bus.write(address, self.registers[A]);
            }
            (0, 5) => {
                self.sp = self.sp_and_next(bus);
                bus.wait();
            }
            (0, 6) => {
                let address = IO | u16::from(self.next(bus));
                self.registers[A] = bus.read(address);
            }
            (0, _) => {
                let address = self.sp_and_next(bus);
                self.set_word_at(H, L, address);
            }
            (1, 1 | 3) => {
                self.pc = self.pop(bus);
                self.accepts_interrupts |= y == 3;
                bus.wait();
            }
            (1, 5) => self.pc = self.hl(),
            (1, 7) => {
                self.sp = self.hl();
                bus.wait();
            }
            (1, 6) => {
                let value = self.pop(bus);
                self.set_word_at(A, FLAGS, value & 0xFFF0);
            }
            (1, _) => {
                let value = self.pop(bus);
                self.set_pair(usize::from(y >> 1), value);
            }
            (2, 4) => bus.write(IO | u16::from(self.registers[C]), self.registers[A]),
            (2, 6) => self.registers[A] = bus.read(IO | u16::from(self.registers[C])),
            (2, 5) => {
                let address = self.next_word(bus);
                bus.write(address, self.registers[A]);
            }
            (2, 7) => {
                let address = self.next_word(bus);
                self.registers[A] = bus.read(address);
            }
            (2, _) | (3, 0) => {
                let address = self.next_word(bus);
                if z == 3 || self.applies(y) {
                    self.pc = address;
                    bus.wait();
                }
            }
            (3, 1) => self.run_bit_group(bus),
            (3, 6) => (self.accepts_interrupts, self.accepts_soon) = (false, false),
            (3, 7) => self.accepts_soon = true,
            (4, 0..=3) | (5, 1) => {
                let address = self.next_word(bus);
                if z == 5 || self.applies(y) {
                    self.call(bus, address);
                }
            }
            (5, 0 | 2 | 4 | 6) => {
                bus.wait();
                let value = if y == 6 { self.word_at(A, FLAGS) } else { self.pair(usize::from(y >> 1)) };
                self.push(bus, value);
            }
            (6, _) => {
                let value = self.next(bus);
                self.combine(y, value);
            }
            (7, _) => self.call(bus, u16::from(y) * 8),
            _ => self.state = State::Stuck,
        }
    }
}
