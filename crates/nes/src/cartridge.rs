use alloc::vec::Vec;

use crate::board::{Board, Mirroring};

const HEADER: usize = 16;
const TRAINER: usize = 512;
const PROGRAM_UNIT: usize = 16 << 10;
const PICTURE_UNIT: usize = 8 << 10;
const SMALLEST_RAM: usize = 8 << 10;
const EXTRA_NAMES: usize = 0x800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NotACartridge,
    CutOff,
    UnknownBoard(u16),
}

pub struct Cartridge {
    program: Vec<u8>,
    picture: Vec<u8>,
    has_picture_ram: bool,
    ram: Vec<u8>,
    extra_names: Vec<u8>,
    board: Board,
    program_places: [usize; 4],
    picture_places: [usize; 8],
}

struct Header {
    program: usize,
    picture: usize,
    board: u16,
    mirroring: Mirroring,
    has_trainer: bool,
    ram: usize,
}

impl Header {
    fn read(file: &[u8]) -> Option<Self> {
        let [b'N', b'E', b'S', 0x1A, program, picture, flags, more, eight, nine, ten, ..] =
            *file.first_chunk::<HEADER>()?
        else {
            return None;
        };
        let is_second_version = more & 0x0C == 0x08;
        let mut header = Self {
            program: program.into(),
            picture: picture.into(),
            board: u16::from(flags >> 4),
            mirroring: match (flags & 8 != 0, flags & 1 != 0) {
                (true, _) => Mirroring::FourTables,
                (_, true) => Mirroring::Vertical,
                _ => Mirroring::Horizontal,
            },
            has_trainer: flags & 4 != 0,
            ram: SMALLEST_RAM,
        };
        // Old tools left text at the end of the header, which reads like the upper half of the number.
        if is_second_version || file[12..HEADER] == [0; 4] {
            header.board |= u16::from(more & 0xF0);
        }
        if is_second_version {
            header.board |= u16::from(eight & 0x0F) << 8;
            header.program |= usize::from(nine & 0x0F) << 8;
            header.picture |= usize::from(nine >> 4) << 8;
            let size = |shift: u8| if shift == 0 { 0 } else { 64 << shift };
            header.ram = (size(ten & 0x0F) + size(ten >> 4)).max(SMALLEST_RAM);
        }
        Some(header)
    }
}

impl Cartridge {
    pub fn new(file: &[u8]) -> Result<Self, Refusal> {
        let header = Header::read(file).filter(|header| header.program > 0).ok_or(Refusal::NotACartridge)?;
        let start = HEADER + if header.has_trainer { TRAINER } else { 0 };
        let (program, picture) = (header.program * PROGRAM_UNIT, header.picture * PICTURE_UNIT);
        let rest = file.get(start..).ok_or(Refusal::CutOff)?;
        let program = rest.get(..program).ok_or(Refusal::CutOff)?;
        let picture = rest.get(program.len()..program.len() + picture).ok_or(Refusal::CutOff)?;
        let has_picture_ram = picture.is_empty();
        let picture = if has_picture_ram { alloc::vec![0; PICTURE_UNIT] } else { picture.to_vec() };
        let board =
            Board::new(header.board, header.mirroring, program.len()).ok_or(Refusal::UnknownBoard(header.board))?;
        let mut cartridge = Self {
            program: program.to_vec(),
            picture,
            has_picture_ram,
            ram: alloc::vec![0; header.ram],
            extra_names: alloc::vec![0; EXTRA_NAMES],
            board,
            program_places: [0; 4],
            picture_places: [0; 8],
        };
        cartridge.follow_board();
        Ok(cartridge)
    }

    fn follow_board(&mut self) {
        self.program_places = self.board.program_banks().map(|bank| (bank << 13) % self.program.len());
        self.picture_places = self.board.picture_banks().map(|bank| (bank << 10) % self.picture.len());
    }

    pub fn has_irq(&self) -> bool {
        self.board.has_irq()
    }

    pub fn sees_addresses(&self) -> bool {
        self.board.sees_addresses()
    }

    pub fn see_address(&mut self, address: u16) {
        self.board.see_address(address);
    }

    pub fn tick(&mut self) {
        self.board.tick();
    }

    pub fn read(&self, address: u16) -> Option<u8> {
        match address {
            0x8000.. => {
                let place = self.program_places[usize::from(address >> 13 & 3)];
                Some(self.program[place | usize::from(address & 0x1FFF)])
            }
            0x6000.. => Some(self.ram[self.place_in_ram(address)]),
            _ => self.board.read_register(address),
        }
    }

    pub fn write(&mut self, address: u16, value: u8) {
        if (0x6000..0x8000).contains(&address) {
            let place = self.place_in_ram(address);
            self.ram[place] = value;
        }
        self.board.write(address, value);
        self.follow_board();
    }

    fn place_in_ram(&self, address: u16) -> usize {
        (self.board.ram_bank() << 13 | usize::from(address & 0x1FFF)) % self.ram.len()
    }

    fn place_of_picture(&self, address: u16) -> usize {
        self.picture_places[usize::from(address >> 10 & 7)] | usize::from(address & 0x3FF)
    }

    pub fn read_picture(&self, address: u16) -> u8 {
        self.picture[self.place_of_picture(address)]
    }

    pub fn write_picture(&mut self, address: u16, value: u8) {
        if self.has_picture_ram {
            let place = self.place_of_picture(address);
            self.picture[place] = value;
        }
    }

    /// The console has memory for two tables of names. A cartridge with four brings the other two along.
    pub fn name_place(&self, address: u16) -> Result<usize, u8> {
        let (table, place) = (usize::from(address >> 10 & 3), usize::from(address & 0x3FF));
        let own = match self.board.mirroring() {
            Mirroring::Horizontal => table >> 1,
            Mirroring::Vertical => table & 1,
            Mirroring::First => 0,
            Mirroring::Second => 1,
            Mirroring::FourTables if table < 2 => table,
            Mirroring::FourTables => return Err(self.extra_names[(table - 2) << 10 | place]),
        };
        Ok(own << 10 | place)
    }

    pub fn write_name(&mut self, address: u16, value: u8) {
        self.extra_names[usize::from(address & 0x7FF)] = value;
    }
}
