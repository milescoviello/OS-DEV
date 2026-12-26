#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mirroring {
    Horizontal,
    Vertical,
    First,
    Second,
    FourTables,
}

const PROGRAM_BANK: usize = 8 << 10;
const PICTURE_BANK: usize = 1 << 10;

#[derive(Default)]
struct Mmc1 {
    shifted: u8,
    count: u8,
    control: u8,
    pictures: [u8; 2],
    program: u8,
}

#[derive(Default)]
struct Mmc3 {
    chosen: u8,
    banks: [u8; 8],
    reload: u8,
    counter: u8,
    reloads: bool,
    is_irq_on: bool,
    has_irq: bool,
    was_high: bool,
    low_for: u8,
}

enum Kind {
    Fixed,
    Mmc1(Mmc1),
    Mmc3(Mmc3),
    Uxrom,
    Cnrom,
    Axrom,
    K1029,
    Gxrom,
    Nina,
    Jaleco87,
    Hes,
    Jaleco140,
    Hengge,
    ColorDreams,
    Multicart225 { kept: [u8; 4] },
    Bnrom,
}

pub struct Board {
    kind: Kind,
    mirroring: Mirroring,
    /// Banks of 8 KiB for the program and of 1 KiB for the pictures.
    program: [usize; 4],
    pictures: [usize; 8],
    last_program: usize,
    ram: usize,
}

impl Board {
    pub fn new(number: u16, mirroring: Mirroring, program: usize) -> Option<Self> {
        let kind = match number {
            0 => Kind::Fixed,
            1 => Kind::Mmc1(Mmc1 { control: 0x0C, ..Mmc1::default() }),
            2 => Kind::Uxrom,
            3 => Kind::Cnrom,
            4 => Kind::Mmc3(Mmc3 { banks: [0, 2, 4, 5, 6, 7, 0, 1], ..Mmc3::default() }),
            7 => Kind::Axrom,
            11 => Kind::ColorDreams,
            15 => Kind::K1029,
            34 | 241 => Kind::Bnrom,
            66 => Kind::Gxrom,
            79 => Kind::Nina,
            87 => Kind::Jaleco87,
            113 => Kind::Hes,
            140 => Kind::Jaleco140,
            177 => Kind::Hengge,
            225 => Kind::Multicart225 { kept: [0; 4] },
            _ => return None,
        };
        let mut board = Self {
            kind,
            mirroring,
            program: [0, 1, 2, 3],
            pictures: [0, 1, 2, 3, 4, 5, 6, 7],
            last_program: program / PROGRAM_BANK - 1,
            ram: 0,
        };
        match board.kind {
            Kind::Uxrom => board.show_halves(0, board.last_program / 2),
            Kind::Mmc1(_) => board.follow_mmc1(),
            Kind::Mmc3(_) => board.follow_mmc3(),
            Kind::Axrom => board.mirroring = Mirroring::First,
            _ => {}
        }
        Some(board)
    }

    pub fn program_banks(&self) -> [usize; 4] {
        self.program
    }

    pub fn picture_banks(&self) -> [usize; 8] {
        self.pictures
    }

    pub fn ram_bank(&self) -> usize {
        self.ram
    }

    pub fn mirroring(&self) -> Mirroring {
        self.mirroring
    }

    fn show_halves(&mut self, first: usize, second: usize) {
        self.program = [first * 2, first * 2 + 1, second * 2, second * 2 + 1];
    }

    fn show_program(&mut self, bank: usize) {
        self.show_halves(bank * 2, bank * 2 + 1);
    }

    fn show_pictures(&mut self, bank: usize) {
        const BANKS: usize = (8 << 10) / PICTURE_BANK;
        self.pictures = core::array::from_fn(|at| bank * BANKS + at);
    }

    fn mirror(&mut self, is_horizontal: bool) {
        self.mirroring = if is_horizontal { Mirroring::Horizontal } else { Mirroring::Vertical };
    }

    pub fn read_register(&self, address: u16) -> Option<u8> {
        match self.kind {
            Kind::Multicart225 { kept } if address >= 0x5800 => Some(kept[usize::from(address & 3)]),
            _ => None,
        }
    }

    pub fn write(&mut self, address: u16, value: u8) {
        let bits = |shift: u8, mask: u8| usize::from(value >> shift & mask);
        let is_rom = address >= 0x8000;
        let is_ram = (0x6000..0x8000).contains(&address);
        let is_below = address & 0xE100 == 0x4100;
        match &mut self.kind {
            Kind::Fixed => {}
            Kind::Mmc1(_) if is_rom => self.write_mmc1(address, value),
            Kind::Mmc3(_) if is_rom => self.write_mmc3(address, value),
            Kind::Uxrom if is_rom => self.show_halves(value.into(), self.last_program / 2),
            Kind::Cnrom if is_rom => self.show_pictures(value.into()),
            Kind::Axrom if is_rom => {
                self.show_program(bits(0, 7));
                self.mirroring = if bits(4, 1) == 0 { Mirroring::First } else { Mirroring::Second };
            }
            Kind::K1029 if is_rom => {
                let bank = bits(0, 0x3F);
                match address & 3 {
                    0 => self.show_halves(bank, bank | 1),
                    1 => self.show_halves(bank, bank | 7),
                    2 => self.program = [bank * 2 + bits(7, 1); 4],
                    _ => self.show_halves(bank, bank),
                }
                self.mirror(bits(6, 1) != 0);
            }
            Kind::Gxrom if is_rom => {
                self.show_program(bits(4, 3));
                self.show_pictures(bits(0, 3));
            }
            Kind::ColorDreams if is_rom => {
                self.show_program(bits(0, 3));
                self.show_pictures(bits(4, 15));
            }
            Kind::Nina if is_below => {
                self.show_program(bits(3, 1));
                self.show_pictures(bits(0, 7));
            }
            Kind::Hes if is_below => {
                self.show_program(bits(3, 7));
                self.show_pictures(bits(0, 7) | bits(6, 1) << 3);
                self.mirror(bits(7, 1) == 0);
            }
            Kind::Jaleco87 if is_ram => self.show_pictures(bits(1, 1) | bits(0, 1) << 1),
            Kind::Jaleco140 if is_ram => {
                self.show_program(bits(4, 3));
                self.show_pictures(bits(0, 15));
            }
            Kind::Hengge if is_rom => {
                self.show_program(bits(0, 0x1F));
                self.mirror(bits(5, 1) != 0);
            }
            Kind::Bnrom if is_rom => self.show_program(value.into()),
            Kind::Multicart225 { kept } if (0x5800..0x6000).contains(&address) => {
                kept[usize::from(address & 3)] = value & 0x0F;
            }
            Kind::Multicart225 { .. } if is_rom => {
                let high = usize::from(address >> 14 & 1) << 6;
                let bank = usize::from(address >> 6 & 0x3F) | high;
                if address & 0x1000 == 0 {
                    self.show_program(bank / 2)
                } else {
                    self.show_halves(bank, bank)
                }
                self.show_pictures(usize::from(address & 0x3F) | high);
                self.mirror(address & 0x2000 != 0);
            }
            _ => {}
        }
    }

    fn write_mmc1(&mut self, address: u16, value: u8) {
        let Kind::Mmc1(chip) = &mut self.kind else { return };
        if value & 0x80 != 0 {
            (chip.shifted, chip.count) = (0, 0);
            chip.control |= 0x0C;
            return self.follow_mmc1();
        }
        chip.shifted |= (value & 1) << chip.count;
        chip.count += 1;
        if chip.count < 5 {
            return;
        }
        match address >> 13 & 3 {
            0 => chip.control = chip.shifted,
            1 => chip.pictures[0] = chip.shifted,
            2 => chip.pictures[1] = chip.shifted,
            _ => chip.program = chip.shifted,
        }
        (chip.shifted, chip.count) = (0, 0);
        self.follow_mmc1();
    }

    fn follow_mmc1(&mut self) {
        let Kind::Mmc1(Mmc1 { control, pictures, program, .. }) = self.kind else { return };
        self.mirroring =
            [Mirroring::First, Mirroring::Second, Mirroring::Vertical, Mirroring::Horizontal][usize::from(control & 3)];
        let [first, second] = pictures.map(usize::from);
        if control & 0x10 == 0 {
            self.show_pictures(first / 2);
        } else {
            self.pictures = core::array::from_fn(|at| if at < 4 { first * 4 + at } else { second * 4 + at - 4 });
        }
        // Cartridges with more than 256 KiB or with more RAM use bits of the picture register for it.
        let half = if self.last_program >= 32 { first & 0x10 } else { 0 };
        self.ram = first >> 2 & 3;
        let bank = usize::from(program & 0x0F) | half;
        let last = (self.last_program / 2).min(half | 0x0F);
        match control >> 2 & 3 {
            2 => self.show_halves(half, bank),
            3 => self.show_halves(bank, last),
            _ => self.show_program(bank / 2),
        }
    }

    fn write_mmc3(&mut self, address: u16, value: u8) {
        let Kind::Mmc3(chip) = &mut self.kind else { return };
        match (address >> 13 & 3, address & 1) {
            (0, 0) => chip.chosen = value,
            (0, _) => chip.banks[usize::from(chip.chosen & 7)] = value,
            (1, 0) => {
                if self.mirroring != Mirroring::FourTables {
                    self.mirror(value & 1 != 0);
                }
                return;
            }
            (2, 0) => chip.reload = value,
            (2, _) => (chip.counter, chip.reloads) = (0, true),
            (3, 0) => (chip.is_irq_on, chip.has_irq) = (false, false),
            (3, _) => chip.is_irq_on = true,
            _ => {}
        }
        self.follow_mmc3();
    }

    fn follow_mmc3(&mut self) {
        let Kind::Mmc3(Mmc3 { chosen, banks, .. }) = self.kind else { return };
        let banks = banks.map(usize::from);
        let two = |bank: usize| [bank & !1, bank | 1];
        let [[a, b], [c, d]] = [two(banks[0]), two(banks[1])];
        let [e, f, g, h] = [banks[2], banks[3], banks[4], banks[5]];
        self.pictures = if chosen & 0x80 == 0 { [a, b, c, d, e, f, g, h] } else { [e, f, g, h, a, b, c, d] };
        let (first, second, before_last) = (banks[6] & 0x3F, banks[7] & 0x3F, self.last_program - 1);
        self.program = if chosen & 0x40 == 0 {
            [first, second, before_last, self.last_program]
        } else {
            [before_last, second, first, self.last_program]
        };
    }

    pub fn has_irq(&self) -> bool {
        matches!(&self.kind, Kind::Mmc3(chip) if chip.has_irq)
    }

    pub fn sees_addresses(&self) -> bool {
        matches!(self.kind, Kind::Mmc3(_))
    }

    /// The chip counts how often line 12 of the picture address goes up after it was down for a while.
    pub fn see_address(&mut self, address: u16) {
        const SHORTEST: u8 = 3;
        let Kind::Mmc3(chip) = &mut self.kind else { return };
        let is_high = address & 0x1000 != 0;
        if is_high && !chip.was_high && chip.low_for >= SHORTEST {
            if chip.counter == 0 || chip.reloads {
                chip.counter = chip.reload;
                chip.reloads = false;
            } else {
                chip.counter -= 1;
            }
            chip.has_irq |= chip.counter == 0 && chip.is_irq_on;
        }
        if is_high {
            chip.low_for = 0;
        }
        chip.was_high = is_high;
    }

    /// Once for each cycle of the processor.
    pub fn tick(&mut self) {
        if let Kind::Mmc3(chip) = &mut self.kind
            && !chip.was_high
        {
            chip.low_for = chip.low_for.saturating_add(1);
        }
    }
}
