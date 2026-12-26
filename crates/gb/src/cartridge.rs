use alloc::vec::Vec;

const LOW_BANK: usize = 16 << 10;
const RAM_BANK: usize = 8 << 10;
const CLOCKS_IN_A_SECOND: u32 = 1 << 22;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    CutOff,
    UnknownBoard(u8),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Board {
    Fixed,
    Mbc1,
    Mbc2,
    Mbc3,
    Mbc5,
}

#[derive(Default)]
struct Clock {
    parts: [u8; 5],
    seen: [u8; 5],
    fraction: u32,
    was_zero: bool,
}

const IS_STOPPED: u8 = 0x40;
const HAS_WRAPPED: u8 = 0x80;

impl Clock {
    fn pass(&mut self, clocks: u32) {
        let [seconds, minutes, hours, days, high] = &mut self.parts;
        if *high & IS_STOPPED != 0 {
            return;
        }
        self.fraction += clocks;
        if self.fraction < CLOCKS_IN_A_SECOND {
            return;
        }
        self.fraction -= CLOCKS_IN_A_SECOND;
        for (part, limit, mask) in [(seconds, 60, 0x3F), (minutes, 60, 0x3F), (hours, 24, 0x1F)] {
            *part = (*part + 1) & mask;
            if *part != limit {
                return;
            }
            *part = 0;
        }
        *days = days.wrapping_add(1);
        if *days == 0 {
            *high = if *high & 1 == 0 { *high | 1 } else { *high & !1 | HAS_WRAPPED };
        }
    }
}

pub struct Cartridge {
    program: Vec<u8>,
    ram: Vec<u8>,
    board: Board,
    bank: u16,
    ram_bank: u8,
    has_ram_on: bool,
    uses_second_mode: bool,
    clock: Clock,
    places: [usize; 2],
    ram_place: usize,
}

impl Cartridge {
    pub fn new(file: &[u8]) -> Result<Self, Refusal> {
        let (Some(&[kind, _, ram]), true) =
            (file.get(0x147..).and_then(<[u8]>::first_chunk), file.len() >= 2 * LOW_BANK)
        else {
            return Err(Refusal::CutOff);
        };
        let board = match kind {
            0x00 | 0x08 | 0x09 => Board::Fixed,
            0x01..=0x03 => Board::Mbc1,
            0x05 | 0x06 => Board::Mbc2,
            0x0F..=0x13 => Board::Mbc3,
            0x19..=0x1E => Board::Mbc5,
            _ => return Err(Refusal::UnknownBoard(kind)),
        };
        let ram = match (board, ram) {
            (Board::Mbc2, _) => 512,
            (_, 1 | 2) => RAM_BANK,
            (_, 3) => 4 * RAM_BANK,
            (_, 4) => 16 * RAM_BANK,
            (_, 5) => 8 * RAM_BANK,
            _ => 0,
        };
        let mut program = file.to_vec();
        program.resize(file.len().next_multiple_of(LOW_BANK), 0xFF);
        let mut cartridge = Self {
            program,
            ram: alloc::vec![0xFF; ram],
            board,
            bank: 1,
            ram_bank: 0,
            has_ram_on: false,
            uses_second_mode: false,
            clock: Clock::default(),
            places: [0; 2],
            ram_place: 0,
        };
        cartridge.follow();
        Ok(cartridge)
    }

    fn follow(&mut self) {
        let (high, is_mbc1) = (usize::from(self.ram_bank & 3), self.board == Board::Mbc1);
        let bank = usize::from(self.bank) | if is_mbc1 { high << 5 } else { 0 };
        let first = if is_mbc1 && self.uses_second_mode { high << 5 } else { 0 };
        self.places = [first, bank].map(|bank| bank * LOW_BANK % self.program.len());
        let ram_bank = match self.board {
            Board::Mbc1 if !self.uses_second_mode => 0,
            Board::Mbc1 => high,
            _ => self.ram_bank.into(),
        };
        self.ram_place = if self.ram.is_empty() { 0 } else { ram_bank * RAM_BANK % self.ram.len() };
    }

    pub fn pass(&mut self, clocks: u32) {
        if self.board == Board::Mbc3 {
            self.clock.pass(clocks);
        }
    }

    pub fn read(&self, address: u16) -> u8 {
        self.program[self.places[usize::from(address >> 14 & 1)] | usize::from(address & 0x3FFF)]
    }

    fn clock_part(&self) -> Option<usize> {
        let part = usize::from(self.ram_bank).checked_sub(8).filter(|&part| part < 5);
        part.filter(|_| self.board == Board::Mbc3)
    }

    fn place_in_ram(&self, address: u16) -> Option<usize> {
        let len = self.ram.len();
        (self.has_ram_on && len > 0).then(|| (self.ram_place | usize::from(address & 0x1FFF)) % len)
    }

    pub fn read_ram(&self, address: u16) -> u8 {
        if let (Some(part), true) = (self.clock_part(), self.has_ram_on) {
            return self.clock.seen[part];
        }
        let value = self.place_in_ram(address).map_or(0xFF, |place| self.ram[place]);
        if self.board == Board::Mbc2 { value | 0xF0 } else { value }
    }

    pub fn write_ram(&mut self, address: u16, value: u8) {
        if let (Some(part), true) = (self.clock_part(), self.has_ram_on) {
            self.clock.parts[part] = value & [0x3F, 0x3F, 0x1F, 0xFF, 0xC1][part];
            self.clock.fraction = if part == 0 { 0 } else { self.clock.fraction };
        } else if let Some(place) = self.place_in_ram(address) {
            self.ram[place] = value;
        }
    }

    pub fn write(&mut self, address: u16, value: u8) {
        let at_least_1 = |bank: u8| u16::from(bank.max(1));
        match (self.board, address >> 13) {
            (Board::Fixed, _) => return,
            (Board::Mbc2, 0 | 1) if address & 0x100 != 0 => self.bank = at_least_1(value & 0x0F),
            (_, 0) | (Board::Mbc2, 1) => self.has_ram_on = value & 0x0F == 0x0A,
            (Board::Mbc1, 1) => self.bank = at_least_1(value & 0x1F),
            (Board::Mbc3, 1) => self.bank = at_least_1(value & 0x7F),
            (Board::Mbc5, 1) if address < 0x3000 => self.bank = self.bank & 0x100 | u16::from(value),
            (Board::Mbc5, 1) => self.bank = self.bank & 0xFF | u16::from(value & 1) << 8,
            (Board::Mbc1, 2) => self.ram_bank = value & 3,
            (Board::Mbc3 | Board::Mbc5, 2) => self.ram_bank = value & 0x0F,
            (Board::Mbc1, _) => self.uses_second_mode = value & 1 != 0,
            (Board::Mbc3, _) => {
                if value == 1 && self.clock.was_zero {
                    self.clock.seen = self.clock.parts;
                }
                self.clock.was_zero = value == 0;
            }
            _ => {}
        }
        self.follow();
    }
}
