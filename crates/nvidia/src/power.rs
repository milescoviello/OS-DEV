use alloc::vec::Vec;

use crate::falcon::Falcon;
use crate::registers::{Registers, say};
use crate::rom::{Rom, Table};

const UNIT: Falcon = Falcon(0x10_A000);
const PROGRESS: u32 = 0x040;
const CONTROL: u32 = 0x100;
const ENTRY: u32 = 0x104;
const STATE: u32 = 0x10C;
const BEGINS: u32 = 0x5000;
const IS_DONE: u32 = 0x2000;
const MOST_MS: u32 = 2000;

const STARTS_CARD: u8 = 0x04;
const DESCRIPTION_BYTES: u32 = 0x30;
const MOST_ENTRIES: u8 = 32;
const MOST_ENTRY_BYTES: u8 = 64;

const TABLES: u32 = 0x14;
const BOOT_SCRIPTS: u32 = 0x18;

struct Piece {
    at: u32,
    bytes: u32,
    to: u32,
}

pub struct Program {
    entry: u32,
    arguments: u32,
    boot: Piece,
    code: Piece,
    data: Piece,
}

impl Program {
    pub fn find(rom: &Rom, table: &Table) -> Option<Self> {
        if table.version != 2 || table.len < 4 {
            return None;
        }
        let list = Some(rom.word(table.at)).filter(|&list| list != 0 && rom.is_inside(list.wrapping_add(4)))?;
        let [header, bytes, count] = [1, 2, 3].map(|offset| rom.byte(list + offset));
        if bytes == 0 || bytes > MOST_ENTRY_BYTES || header > MOST_ENTRY_BYTES || count > MOST_ENTRIES {
            return None;
        }
        let first = list + u32::from(header);
        let mut entries = (0..u32::from(count)).map(|index| first + index * u32::from(bytes));
        entries.find_map(|entry| (rom.byte(entry) == STARTS_CARD).then(|| Self::read(rom, rom.word(entry + 2)))?)
    }

    fn read(rom: &Rom, at: u32) -> Option<Self> {
        let start = at.checked_add(DESCRIPTION_BYTES).filter(|&start| at != 0 && rom.is_inside(start))?;
        let [entry, arguments, base, skipped, boot_end, code_bytes, data_at, data_to, data_bytes] =
            [0x08, 0x0C, 0x10, 0x18, 0x1C, 0x20, 0x24, 0x28, 0x2C].map(|offset| rom.word(at + offset));
        let boot = Piece { at: start, bytes: boot_end.checked_sub(skipped)?, to: base.wrapping_add(skipped) };
        let code =
            Piece { at: start.checked_add(boot.bytes)?, bytes: code_bytes, to: boot.to.wrapping_add(boot.bytes) };
        let data = Piece { at: start.checked_add(data_at)?, bytes: data_bytes, to: data_to };
        let is_real = (1..0x1_0000).contains(&boot.bytes)
            && (1..0x4_0000).contains(&code.bytes)
            && data.bytes < 0x4_0000
            && [&code, &data]
                .iter()
                .all(|piece| piece.at.checked_add(piece.bytes).is_some_and(|end| rom.is_inside(end)));
        is_real.then_some(Self { entry, arguments, boot, code, data })
    }

    fn argument_place(&self, registers: &mut Registers, offset: u32) -> u32 {
        const LIST: u32 = 0x08;
        let list = UNIT.read_data(registers, self.arguments.wrapping_add(LIST));
        UNIT.read_data(registers, list.wrapping_add(offset))
    }

    fn load(&self, registers: &mut Registers, rom: &Rom, tables: u32) -> Option<()> {
        for (piece, is_secure) in [(&self.boot, false), (&self.code, true)] {
            let mut words = Vec::new();
            words.try_reserve_exact(piece.bytes.div_ceil(4) as usize).ok()?;
            words.extend(rom.words(piece.at, piece.bytes));
            UNIT.load_code(registers, piece.to, &words, piece.to >> 8, is_secure);
        }
        UNIT.load_data(registers, self.data.to, rom.words(self.data.at, self.data.bytes));
        for (argument, table) in [(0x08, TABLES), (0x10, BOOT_SCRIPTS)] {
            let to = self.argument_place(registers, argument);
            UNIT.load_data(registers, to, rom.words(rom.half(tables + table), rom.half(tables + table + 2)));
        }
        Some(())
    }

    pub fn run(&self, registers: &mut Registers, rom: &Rom, tables: u32) -> bool {
        UNIT.silence(registers);
        for _ in 0..2 {
            if !UNIT.reset(registers) {
                say!(registers, "the power unit does not finish clearing its memory");
                return false;
            }
        }
        UNIT.tell_identity(registers);
        if self.load(registers, rom, tables).is_none() {
            say!(registers, "no memory for the power unit's program");
            return false;
        }
        UNIT.write(registers, PROGRESS, BEGINS);
        UNIT.write(registers, ENTRY, self.entry);
        UNIT.write(registers, STATE, 0);
        UNIT.write(registers, CONTROL, 2);
        let is_done = registers.wait_for(UNIT.0 + PROGRESS, IS_DONE, IS_DONE, MOST_MS);
        say!(registers, "the power unit {} the start of the card", if is_done { "finished" } else { "did not finish" });
        true
    }
}
