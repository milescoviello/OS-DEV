use alloc::vec::Vec;

const CLOCK: u32 = 1_789_773;
const MOST_SAMPLES: usize = 4096;
const LENGTHS: [u8; 32] = [
    10, 254, 20, 2, 40, 4, 80, 6, 160, 8, 60, 10, 14, 12, 26, 14, 12, 16, 24, 18, 48, 20, 96, 22, 192, 24, 72, 26, 16,
    28, 32, 30,
];
const NOISE_PERIODS: [u16; 16] = [4, 8, 16, 32, 64, 96, 128, 160, 202, 254, 380, 508, 762, 1016, 2034, 4068];
const DELTA_PERIODS: [u16; 16] = [428, 380, 340, 320, 286, 254, 226, 214, 190, 160, 142, 128, 106, 84, 72, 54];
const DUTIES: [u8; 4] = [0b0100_0000, 0b0110_0000, 0b0111_1000, 0b1001_1111];

#[derive(Clone, Copy, Default)]
struct Envelope {
    settings: u8,
    starts: bool,
    level: u8,
    divider: u8,
}

impl Envelope {
    fn tick(&mut self) {
        let period = self.settings & 0x0F;
        if core::mem::take(&mut self.starts) {
            (self.level, self.divider) = (15, period);
        } else if self.divider > 0 {
            self.divider -= 1;
        } else {
            self.divider = period;
            self.level = match self.level {
                0 if self.settings & 0x20 != 0 => 15,
                level => level.saturating_sub(1),
            };
        }
    }

    fn volume(&self) -> u8 {
        if self.settings & 0x10 != 0 { self.settings & 0x0F } else { self.level }
    }
}

#[derive(Clone, Copy, Default)]
struct Length {
    is_on: bool,
    is_held: bool,
    left: u8,
}

impl Length {
    fn load(&mut self, value: u8) {
        if self.is_on {
            self.left = LENGTHS[usize::from(value >> 3)];
        }
    }

    fn tick(&mut self) {
        if !self.is_held {
            self.left = self.left.saturating_sub(1);
        }
    }

    fn switch(&mut self, is_on: bool) {
        self.is_on = is_on;
        if !is_on {
            self.left = 0;
        }
    }
}

#[derive(Default)]
struct Pulse {
    /// The first pulse channel goes down one step further when it sweeps, because it adds without the carry.
    is_first: bool,
    envelope: Envelope,
    length: Length,
    duty: u8,
    step: u8,
    period: u16,
    timer: u16,
    sweep: u8,
    sweep_divider: u8,
    sweep_restarts: bool,
}

impl Pulse {
    fn write(&mut self, register: u16, value: u8) {
        match register & 3 {
            0 => {
                self.duty = value >> 6;
                self.length.is_held = value & 0x20 != 0;
                self.envelope.settings = value;
            }
            1 => (self.sweep, self.sweep_restarts) = (value, true),
            2 => self.period = self.period & 0x700 | u16::from(value),
            _ => {
                self.period = self.period & 0xFF | u16::from(value & 7) << 8;
                self.length.load(value);
                self.step = 0;
                self.envelope.starts = true;
            }
        }
    }

    fn swept(&self) -> u16 {
        let change = self.period >> (self.sweep & 7);
        if self.sweep & 8 == 0 {
            return self.period + change;
        }
        self.period.saturating_sub(change + u16::from(self.is_first))
    }

    fn tick_sweep(&mut self) {
        let is_active = self.sweep & 0x80 != 0 && self.sweep & 7 != 0;
        if self.sweep_divider == 0 && is_active && self.period >= 8 && self.swept() <= 0x7FF {
            self.period = self.swept();
        }
        if self.sweep_divider == 0 || self.sweep_restarts {
            self.sweep_divider = self.sweep >> 4 & 7;
            self.sweep_restarts = false;
        } else {
            self.sweep_divider -= 1;
        }
    }

    fn tick(&mut self) -> bool {
        if self.timer > 0 {
            self.timer -= 1;
            return false;
        }
        self.timer = self.period;
        self.step = (self.step + 1) & 7;
        true
    }

    fn level(&self) -> u8 {
        let is_heard = self.length.left > 0 && self.period >= 8 && (self.sweep & 8 != 0 || self.swept() <= 0x7FF);
        let is_high = DUTIES[usize::from(self.duty)] << self.step & 0x80 != 0;
        if is_heard && is_high { self.envelope.volume() } else { 0 }
    }
}

#[derive(Default)]
struct Triangle {
    length: Length,
    settings: u8,
    counter: u8,
    reloads: bool,
    period: u16,
    timer: u16,
    step: u8,
}

impl Triangle {
    fn write(&mut self, register: u16, value: u8) {
        match register & 3 {
            0 => {
                self.settings = value;
                self.length.is_held = value & 0x80 != 0;
            }
            2 => self.period = self.period & 0x700 | u16::from(value),
            3 => {
                self.period = self.period & 0xFF | u16::from(value & 7) << 8;
                self.length.load(value);
                self.reloads = true;
            }
            _ => {}
        }
    }

    fn tick_counter(&mut self) {
        self.counter = if self.reloads { self.settings & 0x7F } else { self.counter.saturating_sub(1) };
        if self.settings & 0x80 == 0 {
            self.reloads = false;
        }
    }

    fn tick(&mut self) -> bool {
        if self.timer > 0 {
            self.timer -= 1;
            return false;
        }
        self.timer = self.period;
        // Shorter periods are above what anyone hears, and only click.
        if self.length.left > 0 && self.counter > 0 && self.period >= 2 {
            self.step = (self.step + 1) & 31;
        }
        true
    }

    fn level(&self) -> u8 {
        if self.step < 16 { 15 - self.step } else { self.step - 16 }
    }
}

struct Noise {
    envelope: Envelope,
    length: Length,
    is_short: bool,
    period: u16,
    timer: u16,
    bits: u16,
}

impl Noise {
    fn write(&mut self, register: u16, value: u8) {
        match register & 3 {
            0 => {
                self.length.is_held = value & 0x20 != 0;
                self.envelope.settings = value;
            }
            2 => (self.is_short, self.period) = (value & 0x80 != 0, NOISE_PERIODS[usize::from(value & 0x0F)]),
            3 => {
                self.length.load(value);
                self.envelope.starts = true;
            }
            _ => {}
        }
    }

    fn tick(&mut self) -> bool {
        if self.timer > 0 {
            self.timer -= 1;
            return false;
        }
        self.timer = self.period - 1;
        let other = if self.is_short { self.bits >> 6 } else { self.bits >> 1 };
        self.bits = self.bits >> 1 | ((self.bits ^ other) & 1) << 14;
        true
    }

    fn level(&self) -> u8 {
        if self.length.left > 0 && self.bits & 1 == 0 { self.envelope.volume() } else { 0 }
    }
}

#[derive(Default)]
struct Delta {
    settings: u8,
    level: u8,
    start: u16,
    len: u16,
    address: u16,
    left: u16,
    kept: Option<u8>,
    bits: u8,
    bits_left: u8,
    is_silent: bool,
    timer: u16,
    has_irq: bool,
}

impl Delta {
    fn write(&mut self, register: u16, value: u8) {
        match register & 3 {
            0 => {
                self.settings = value;
                self.has_irq &= value & 0x80 != 0;
            }
            1 => self.level = value & 0x7F,
            2 => self.start = 0xC000 | u16::from(value) << 6,
            _ => self.len = u16::from(value) << 4 | 1,
        }
    }

    fn switch(&mut self, is_on: bool) {
        self.has_irq = false;
        if !is_on {
            self.left = 0;
        } else if self.left == 0 {
            (self.address, self.left) = (self.start, self.len);
        }
    }

    fn give(&mut self, value: u8) {
        self.kept = Some(value);
        self.address = self.address.checked_add(1).unwrap_or(0x8000);
        self.left -= 1;
        if self.left == 0 {
            if self.settings & 0x40 != 0 {
                (self.address, self.left) = (self.start, self.len);
            } else {
                self.has_irq = self.settings & 0x80 != 0;
            }
        }
    }

    fn tick(&mut self) -> bool {
        if self.timer > 0 {
            self.timer -= 1;
            return false;
        }
        self.timer = DELTA_PERIODS[usize::from(self.settings & 0x0F)] - 1;
        if !self.is_silent {
            match self.bits & 1 {
                0 if self.level >= 2 => self.level -= 2,
                1 if self.level <= 125 => self.level += 2,
                _ => {}
            }
        }
        self.bits >>= 1;
        self.bits_left = self.bits_left.saturating_sub(1);
        if self.bits_left == 0 {
            self.bits_left = 8;
            let next = self.kept.take();
            (self.is_silent, self.bits) = (next.is_none(), next.unwrap_or(0));
        }
        true
    }
}

pub struct Apu {
    pulses: [Pulse; 2],
    triangle: Triangle,
    noise: Noise,
    delta: Delta,
    has_five_steps: bool,
    is_irq_off: bool,
    has_irq: bool,
    cycle: u32,
    written: u8,
    restarts_in: u8,
    is_odd: bool,
    rate: u32,
    phase: u32,
    level: u32,
    is_changed: bool,
    sum: u32,
    count: u32,
    slow: i32,
    pub samples: Vec<i16>,
}

impl Apu {
    pub fn new(rate: u32) -> Self {
        let mut samples = Vec::new();
        samples.reserve_exact(MOST_SAMPLES);
        Self {
            pulses: [Pulse { is_first: true, ..Pulse::default() }, Pulse::default()],
            triangle: Triangle::default(),
            noise: Noise {
                envelope: Envelope::default(),
                length: Length::default(),
                is_short: false,
                period: NOISE_PERIODS[0],
                timer: 0,
                bits: 1,
            },
            delta: Delta { is_silent: true, ..Delta::default() },
            has_five_steps: false,
            is_irq_off: false,
            has_irq: false,
            cycle: 0,
            written: 0,
            restarts_in: 0,
            is_odd: false,
            rate,
            phase: 0,
            level: 0,
            is_changed: true,
            sum: 0,
            count: 0,
            slow: 0,
            samples,
        }
    }

    pub fn restart(&mut self) {
        self.write(0x4015, 0);
        self.write(0x4017, self.written);
        self.has_irq = false;
    }

    pub fn wants_irq(&self) -> bool {
        self.has_irq || self.delta.has_irq
    }

    pub fn wanted_address(&self) -> Option<u16> {
        (self.delta.kept.is_none() && self.delta.left > 0).then_some(self.delta.address)
    }

    pub fn give(&mut self, value: u8) {
        self.delta.give(value);
    }

    fn lengths(&mut self) -> [&mut Length; 4] {
        let [first, second] = &mut self.pulses;
        [&mut first.length, &mut second.length, &mut self.triangle.length, &mut self.noise.length]
    }

    pub fn read_status(&mut self) -> u8 {
        let mut status = u8::from(self.delta.left > 0) << 4;
        for (bit, length) in self.lengths().into_iter().enumerate() {
            status |= u8::from(length.left > 0) << bit;
        }
        status |= u8::from(self.has_irq) << 6 | u8::from(self.delta.has_irq) << 7;
        self.has_irq = false;
        status
    }

    pub fn write(&mut self, address: u16, value: u8) {
        self.is_changed = true;
        match address {
            0x4000..=0x4007 => self.pulses[usize::from(address >> 2 & 1)].write(address, value),
            0x4008..=0x400B => self.triangle.write(address, value),
            0x400C..=0x400F => self.noise.write(address, value),
            0x4010..=0x4013 => self.delta.write(address, value),
            0x4015 => {
                for (bit, length) in self.lengths().into_iter().enumerate() {
                    length.switch(value >> bit & 1 != 0);
                }
                self.delta.switch(value & 0x10 != 0);
            }
            0x4017 => {
                (self.has_five_steps, self.is_irq_off) = (value & 0x80 != 0, value & 0x40 != 0);
                self.has_irq &= !self.is_irq_off;
                self.written = value;
                self.restarts_in = if self.is_odd { 4 } else { 3 };
            }
            _ => {}
        }
    }

    fn tick_quarter(&mut self) {
        self.is_changed = true;
        self.pulses.iter_mut().for_each(|pulse| pulse.envelope.tick());
        self.noise.envelope.tick();
        self.triangle.tick_counter();
    }

    fn tick_half(&mut self) {
        self.lengths().into_iter().for_each(Length::tick);
        self.pulses.iter_mut().for_each(Pulse::tick_sweep);
    }

    fn tick_frame(&mut self) {
        self.cycle += 1;
        if self.restarts_in > 0 {
            self.restarts_in -= 1;
            if self.restarts_in == 0 {
                self.cycle = 0;
                if self.has_five_steps {
                    self.tick_quarter();
                    self.tick_half();
                }
            }
        }
        match (self.cycle, self.has_five_steps) {
            (7457 | 22371, _) => self.tick_quarter(),
            (14913, _) | (29829, false) | (37281, true) => {
                self.tick_quarter();
                self.tick_half();
            }
            _ => {}
        }
        if self.cycle >= 29828 && !self.has_five_steps {
            self.has_irq |= !self.is_irq_off;
        }
        if self.cycle == if self.has_five_steps { 37282 } else { 29830 } {
            self.cycle = 0;
        }
    }

    pub fn tick(&mut self) {
        self.tick_frame();
        self.is_changed |= self.triangle.tick();
        self.is_changed |= self.noise.tick();
        self.is_changed |= self.delta.tick();
        if self.is_odd {
            let [first, second] = &mut self.pulses;
            self.is_changed |= first.tick() | second.tick();
        }
        self.is_odd = !self.is_odd;
        if core::mem::take(&mut self.is_changed) {
            self.level = self.mixed();
        }
        self.sum += self.level;
        self.count += 1;
        self.phase += self.rate;
        if self.phase >= CLOCK {
            self.phase -= CLOCK;
            self.keep_sample();
        }
    }

    /// The two resistor networks of the console, as fractions of 32768.
    fn mixed(&self) -> u32 {
        let pulses: u32 = self.pulses.iter().map(|pulse| u32::from(pulse.level())).sum();
        let others = u64::from(self.triangle.level()) * 2_741_600
            + u64::from(self.noise.level()) * 1_843_200
            + u64::from(self.delta.level) * 996_300;
        let pulses = pulses * 3_130_000 / (8128 + 100 * pulses);
        let others = (5_224_000 * others / (22_570_000_000 + 100 * others)) as u32;
        pulses + others
    }

    /// Without the slow part a level that stays would click when the sound starts and ends.
    fn keep_sample(&mut self) {
        let level = (self.sum / self.count.max(1)) as i32;
        (self.sum, self.count) = (0, 0);
        self.slow += ((level << 8) - self.slow) >> 8;
        if self.samples.len() < MOST_SAMPLES {
            self.samples.push((level - (self.slow >> 8)).clamp(i16::MIN.into(), i16::MAX.into()) as i16);
        }
    }
}
