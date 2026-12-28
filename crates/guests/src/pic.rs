pub const BYTES: usize = 16;
const LINES: u8 = 8;
const LINE_OF_SECOND: u8 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Chip {
    lines: u8,
    requested: u8,
    masked: u8,
    served: u8,
    lowest: u8,
    base: u8,
    reads_served: bool,
    polls: bool,
    special_mask: bool,
    start_step: u8,
    ends_itself: bool,
    rotates_at_end: bool,
    is_nested: bool,
    has_fourth_word: bool,
    levels: u8,
    possible_levels: u8,
}

impl Chip {
    fn set_line(&mut self, line: u8, is_high: bool) {
        let bit = 1 << line;
        let is_new = self.lines & bit == 0;
        self.lines = if is_high { self.lines | bit } else { self.lines & !bit };
        if is_high && (is_new || self.levels & bit != 0) {
            self.requested |= bit;
        } else if !is_high && self.levels & bit != 0 {
            self.requested &= !bit;
        }
    }

    fn rank(&self, bits: u8) -> u8 {
        (0..LINES).find(|rank| bits & 1 << ((rank + self.lowest) % LINES) != 0).unwrap_or(LINES)
    }

    fn line_at(&self, rank: u8) -> u8 {
        (rank + self.lowest) % LINES
    }

    fn next(&self, is_first: bool) -> Option<u8> {
        let rank = self.rank(self.requested & !self.masked);
        let mut served = if self.special_mask { self.served & !self.masked } else { self.served };
        if self.is_nested && is_first {
            served &= !(1 << LINE_OF_SECOND);
        }
        (rank < self.rank(served)).then(|| self.line_at(rank))
    }

    fn acknowledge(&mut self, line: u8) {
        let bit = 1 << line;
        if self.levels & bit == 0 {
            self.requested &= !bit;
        }
        if self.ends_itself {
            if self.rotates_at_end {
                self.lowest = (line + 1) % LINES;
            }
        } else {
            self.served |= bit;
        }
    }

    fn end(&mut self, line: u8, rotates: bool) {
        self.served &= !(1 << line);
        if rotates {
            self.lowest = (line + 1) % LINES;
        }
    }

    fn command(&mut self, value: u8) {
        const STARTS: u8 = 0x10;
        const IS_SETTING: u8 = 0x08;
        let line = value & 7;
        if value & STARTS != 0 {
            let Self { levels, possible_levels, base, lines, requested, .. } = *self;
            *self = Self { levels, possible_levels, base, lines, requested: requested & levels, ..Self::default() };
            (self.start_step, self.has_fourth_word) = (1, value & 1 != 0);
        } else if value & IS_SETTING != 0 {
            self.polls = value & 4 != 0;
            if value & 2 != 0 {
                self.reads_served = value & 1 != 0;
            }
            if value & 0x40 != 0 {
                self.special_mask = value & 0x20 != 0;
            }
        } else {
            match value >> 5 {
                operation @ (0 | 4) => self.rotates_at_end = operation == 4,
                operation @ (1 | 5) => {
                    let rank = self.rank(self.served);
                    if rank < LINES {
                        self.end(self.line_at(rank), operation == 5);
                    }
                }
                3 => self.end(line, false),
                6 => self.lowest = (line + 1) % LINES,
                7 => self.end(line, true),
                _ => {}
            }
        }
    }

    fn write(&mut self, is_data: bool, value: u8) {
        if !is_data {
            return self.command(value);
        }
        match self.start_step {
            0 => self.masked = value,
            1 => (self.base, self.start_step) = (value & 0xF8, 2),
            2 => self.start_step = if self.has_fourth_word { 3 } else { 0 },
            _ => (self.is_nested, self.ends_itself, self.start_step) = (value & 0x10 != 0, value & 2 != 0, 0),
        }
    }

    fn read(&mut self, is_data: bool, is_first: bool) -> u8 {
        const HAS_ONE: u8 = 0x80;
        if core::mem::take(&mut self.polls) {
            let Some(line) = self.next(is_first) else { return 7 };
            self.acknowledge(line);
            return HAS_ONE | line;
        }
        match (is_data, self.reads_served) {
            (true, _) => self.masked,
            (false, true) => self.served,
            (false, false) => self.requested,
        }
    }

    fn to_bytes(self) -> [u8; BYTES] {
        [
            self.lines,
            self.requested,
            self.masked,
            self.served,
            self.lowest,
            self.base,
            self.reads_served.into(),
            self.polls.into(),
            self.special_mask.into(),
            self.start_step,
            self.ends_itself.into(),
            self.rotates_at_end.into(),
            self.is_nested.into(),
            self.has_fourth_word.into(),
            self.levels,
            self.possible_levels,
        ]
    }

    fn from_bytes(bytes: &[u8; BYTES]) -> Self {
        let is = |at: usize| bytes[at] != 0;
        Self {
            lines: bytes[0],
            requested: bytes[1],
            masked: bytes[2],
            served: bytes[3],
            lowest: bytes[4] % LINES,
            base: bytes[5],
            reads_served: is(6),
            polls: is(7),
            special_mask: is(8),
            start_step: bytes[9].min(3),
            ends_itself: is(10),
            rotates_at_end: is(11),
            is_nested: is(12),
            has_fourth_word: is(13),
            levels: bytes[14],
            possible_levels: bytes[15],
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Pics([Chip; 2]);

impl Default for Pics {
    fn default() -> Self {
        Self::new()
    }
}

impl Pics {
    pub fn new() -> Self {
        let chip = |possible_levels| Chip { possible_levels, ..Chip::default() };
        Self([chip(0xF8), chip(0xDE)])
    }

    fn pass_on(&mut self) {
        let is_waiting = self.0[1].next(false).is_some();
        self.0[0].set_line(LINE_OF_SECOND, is_waiting);
        self.0[0].set_line(LINE_OF_SECOND, false);
    }

    pub fn set_line(&mut self, line: u8, is_high: bool) {
        if let Some(chip) = self.0.get_mut(usize::from(line / LINES)) {
            chip.set_line(line % LINES, is_high);
            self.pass_on();
        }
    }

    pub fn has_interrupt(&self) -> bool {
        self.0[0].next(true).is_some()
    }

    /// A line that went away again before a CPU asked leaves a CPU with the last vector of its chip.
    pub fn acknowledge(&mut self) -> u8 {
        const NOBODY: u8 = 7;
        let line = self.0[0].next(true);
        if let Some(line) = line {
            self.0[0].acknowledge(line);
        }
        let vector = if line == Some(LINE_OF_SECOND) {
            let line = self.0[1].next(false);
            if let Some(line) = line {
                self.0[1].acknowledge(line);
            }
            self.0[1].base + line.unwrap_or(NOBODY)
        } else {
            self.0[0].base + line.unwrap_or(NOBODY)
        };
        self.pass_on();
        vector
    }

    pub fn write(&mut self, port: u16, value: u8) -> bool {
        match port {
            0x20 | 0x21 => self.0[0].write(port & 1 != 0, value),
            0xA0 | 0xA1 => self.0[1].write(port & 1 != 0, value),
            0x4D0 | 0x4D1 => {
                let chip = &mut self.0[usize::from(port & 1)];
                chip.levels = value & chip.possible_levels;
            }
            _ => return false,
        }
        self.pass_on();
        true
    }

    pub fn read(&mut self, port: u16) -> Option<u8> {
        let value = match port {
            0x20 | 0x21 => self.0[0].read(port & 1 != 0, true),
            0xA0 | 0xA1 => self.0[1].read(port & 1 != 0, false),
            0x4D0 | 0x4D1 => self.0[usize::from(port & 1)].levels,
            _ => return None,
        };
        self.pass_on();
        Some(value)
    }

    pub fn to_bytes(&self, chip: usize) -> [u8; BYTES] {
        self.0[chip].to_bytes()
    }

    pub fn load(&mut self, chip: usize, bytes: &[u8; BYTES]) {
        self.0[chip] = Chip::from_bytes(bytes);
        self.pass_on();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started() -> Pics {
        let mut pics = Pics::new();
        for (port, value) in [
            (0x20, 0x11),
            (0x21, 0x20),
            (0x21, 4),
            (0x21, 1),
            (0xA0, 0x11),
            (0xA1, 0x28),
            (0xA1, 2),
            (0xA1, 1),
            (0x21, 0),
            (0xA1, 0),
        ] {
            assert!(pics.write(port, value));
        }
        pics
    }

    #[test]
    fn a_lower_line_waits_for_the_end_of_a_higher_one() {
        let mut pics = started();
        pics.set_line(4, true);
        pics.set_line(1, true);
        assert_eq!(pics.acknowledge(), 0x21);
        assert!(!pics.has_interrupt());
        pics.write(0x20, 0x20);
        assert_eq!(pics.acknowledge(), 0x24);
        pics.write(0x20, 0x20);
        assert!(!pics.has_interrupt(), "both were edges");
    }

    #[test]
    fn the_second_chip_reports_through_the_first() {
        let mut pics = started();
        pics.set_line(12, true);
        assert_eq!(pics.acknowledge(), 0x2C);
        pics.set_line(12, false);
        pics.write(0xA0, 0x20);
        pics.write(0x20, 0x20);
        assert!(!pics.has_interrupt());
        pics.write(0xA1, 0x10);
        pics.set_line(12, true);
        assert!(!pics.has_interrupt(), "it is masked");
        pics.write(0xA1, 0);
        assert_eq!(pics.acknowledge(), 0x2C);
        assert_eq!((pics.read(0xA1), pics.read(0x1F0)), (Some(0), None));
    }

    #[test]
    fn a_level_stays_until_the_line_is_low() {
        let mut pics = started();
        pics.write(0x4D1, 0xFF);
        assert_eq!(pics.read(0x4D1), Some(0xDE));
        pics.set_line(11, true);
        assert_eq!(pics.acknowledge(), 0x2B);
        pics.write(0xA0, 0x20);
        pics.write(0x20, 0x20);
        assert_eq!(pics.acknowledge(), 0x2B);
        pics.set_line(11, false);
        pics.write(0xA0, 0x20);
        pics.write(0x20, 0x20);
        assert!(!pics.has_interrupt());
        assert_eq!(pics.acknowledge(), 0x27, "nobody asked");
    }

    #[test]
    fn it_survives_being_saved() {
        let mut pics = started();
        pics.set_line(3, true);
        let mut other = Pics::new();
        (0..2).for_each(|chip| other.load(chip, &pics.to_bytes(chip)));
        assert_eq!(other.acknowledge(), 0x23);
    }
}
