use crate::registers::{Registers, is_error, say};

const PAGE_SELECT: u32 = 0x00_1700;
const WINDOW: u32 = 0x70_0000;
const NOT_SELECTED: u32 = u32::MAX;

const WINDOW_TABLES: u32 = 0x00_1704;
const WINDOW_STATE: u32 = 0x00_1710;
const FLUSH: u32 = 0x07_0000;
const TABLE_STATE: u32 = 0x10_0C80;
const HAS_FREE_SLOT: u32 = 0x00FF_0000;
const IS_QUEUED: u32 = 0x8000;
const FORGET_ROOT: u32 = 0x10_0CB8;
const FORGET_ROOT_HIGH: u32 = 0x10_0CEC;
const FORGET: u32 = 0x10_0CBC;
const IS_VALID: u32 = 1 << 31;
const EVERY_PAGE: u32 = 1;
const EVERY_CPU_WINDOW: u32 = 4;
const MOST_MS: u32 = 2000;

pub const BASE: u32 = 0x1000_0000;
const WINDOW_CONTEXT: u32 = BASE;
const LEVELS: [u32; 5] = [BASE + 0x1000, BASE + 0x2000, BASE + 0x3000, BASE + 0x4000 + 8, BASE + 0x5000];
const ROOT: u32 = LEVELS[0];
const PAGES: u32 = LEVELS[4];
const SAMPLES: u32 = BASE + 0x10_0000;
pub const PAGE: u32 = 0x1000;
const LEADS_TO_TABLE: u64 = 1 << 1;
const IS_PAGE: u64 = 1;
const USES_FIVE_LEVELS: u64 = 1 << 10;
const HAS_LARGE_64K_PAGES: u64 = 1 << 11;
const LEAST_WINDOW: u64 = 1 << 20;
const LEAST_MIB: u32 = 512;

pub struct VideoMemory<'a> {
    pub registers: &'a mut Registers,
    before: u32,
    selected: u32,
}

impl<'a> VideoMemory<'a> {
    pub fn open(registers: &'a mut Registers) -> Self {
        let before = registers.read(PAGE_SELECT);
        Self { registers, before, selected: NOT_SELECTED }
    }

    fn select(&mut self, address: u32) -> u32 {
        if address >> 16 != self.selected {
            self.selected = address >> 16;
            self.registers.write(PAGE_SELECT, self.selected);
        }
        WINDOW + (address & 0xFFFF)
    }

    pub fn read(&mut self, address: u32) -> u32 {
        let register = self.select(address);
        self.registers.read(register)
    }

    pub fn write(&mut self, address: u32, value: u32) {
        let register = self.select(address);
        self.registers.write(register, value);
    }

    pub fn write_long(&mut self, address: u32, value: u64) {
        self.write(address, value as u32);
        self.write(address + 4, (value >> 32) as u32);
    }

    pub fn write_all(&mut self, address: u32, words: impl IntoIterator<Item = u32>) {
        (address..).step_by(4).zip(words).for_each(|(address, word)| self.write(address, word));
    }

    pub fn write_bytes(&mut self, address: u32, bytes: &[u8]) {
        self.write_all(
            address,
            bytes.chunks(4).map(|part| part.iter().rev().fold(0, |word, &byte| word << 8 | u32::from(byte))),
        );
    }

    pub fn clear(&mut self, address: u32, bytes: u32) {
        self.write_all(address, (0..bytes).step_by(4).map(|_| 0));
    }

    pub fn map(&mut self, page: u32, place: u32) {
        self.write_long(PAGES + page / PAGE * 8, IS_PAGE | u64::from(place) >> 4);
    }

    pub fn map_to_same_place(&mut self, start: u32, end: u32) {
        (start..end).step_by(PAGE as usize).for_each(|page| self.map(page, BASE + page));
    }

    pub fn write_context(&mut self, context: u32, bytes: u64) {
        self.write_long(context + 0x200, USES_FIVE_LEVELS | HAS_LARGE_64K_PAGES | u64::from(ROOT));
        self.write_long(context + 0x208, bytes - 1);
    }
}

impl Drop for VideoMemory<'_> {
    fn drop(&mut self) {
        self.registers.write(PAGE_SELECT, self.before);
    }
}

fn forget(registers: &mut Registers, what: u32) -> bool {
    registers.poll(MOST_MS, |registers| registers.read(TABLE_STATE) & HAS_FREE_SLOT != 0);
    registers.write(FORGET_ROOT, ROOT >> 12 << 4);
    registers.write(FORGET_ROOT_HIGH, 0);
    registers.write(FORGET, IS_VALID | what);
    registers.wait_for(TABLE_STATE, IS_QUEUED, IS_QUEUED, MOST_MS)
}

pub fn forget_old_pages(registers: &mut Registers) {
    if !forget(registers, EVERY_PAGE) {
        say!(registers, "the card does not say that it has forgotten the old page tables");
    }
}

pub fn flush(registers: &mut Registers) {
    registers.write(FLUSH, 1);
}

pub fn is_flushed(registers: &mut Registers) -> bool {
    registers.wait_for(FLUSH, 2, 0, MOST_MS)
}

fn build_tables(registers: &mut Registers, window: u64) {
    let mut memory = VideoMemory::open(registers);
    memory.clear(WINDOW_CONTEXT, PAGES + PAGE - WINDOW_CONTEXT);
    for number in 0..4 {
        memory.write(SAMPLES + number * PAGE, 0xC0DE_0000 | number);
        memory.write(SAMPLES + number * PAGE + 0x40, 0x5EED_0000 | number);
    }
    for (index, pair) in LEVELS.windows(2).enumerate() {
        if index == 3 {
            memory.write_long(pair[0] - 8, 0);
        }
        memory.write_long(pair[0], LEADS_TO_TABLE | u64::from(pair[1] & !0xFFF) >> 4);
    }
    (0..4).for_each(|number| memory.map(number * PAGE, SAMPLES + (3 - number) * PAGE));
    memory.write_context(WINDOW_CONTEXT, window);
}

/// The first four pages are mapped in reverse order, which shows whether the card follows the tables.
pub fn check_window(registers: &mut Registers, window: u64, memory_mib: u32) -> bool {
    if window < LEAST_WINDOW || memory_mib < LEAST_MIB {
        say!(
            registers,
            "a {window}-byte window and {memory_mib} MiB of video memory are too small for the page tables"
        );
        return false;
    }
    build_tables(registers, window);
    registers.write(WINDOW_TABLES, IS_VALID | WINDOW_CONTEXT >> 12);
    if !registers.wait_for(WINDOW_STATE, 3, 0, MOST_MS) {
        say!(registers, "the memory window stays busy");
    }
    if !forget(registers, EVERY_PAGE | EVERY_CPU_WINDOW) {
        say!(registers, "the card does not say that it has forgotten the old page tables");
    }
    let reads_right = (0..4).all(|number| registers.card.read_memory(number * PAGE) == 0xC0DE_0000 | (3 - number));
    const WRITTEN: u32 = 0xB1A5_B1A5;
    registers.card.write_memory(0x40, WRITTEN);
    flush(registers);
    is_flushed(registers);
    let mut memory = VideoMemory::open(registers);
    let [first, last] = [0, 3].map(|number| memory.read(SAMPLES + number * PAGE + 0x40));
    drop(memory);
    let writes_right = last == WRITTEN && first == 0x5EED_0000;
    say!(
        registers,
        "through the page tables, the memory window reads {} and writes {}",
        name(reads_right),
        name(writes_right)
    );
    reads_right && writes_right
}

fn name(is_right: bool) -> &'static str {
    if is_right { "correctly" } else { "wrong data" }
}

fn sum_partitions(registers: &mut Registers, first: u32, step: u32, count: u32, disabled: u32) -> Option<u32> {
    let mut sum = 0u32;
    for number in (0..count).filter(|number| disabled & 1 << number == 0) {
        let mib = registers.read(first + number * step);
        if is_error(mib) {
            return None;
        }
        sum = sum.wrapping_add(mib);
    }
    Some(sum)
}

/// Chips before 0x120 keep the size of each partition in other registers than those from 0x120 on. The Pascal chips
/// with GDDR5 give the sum, which is the only one that has been compared with a real card.
pub fn measure(registers: &mut Registers, chip: u32) -> Option<(u32, bool)> {
    const MOST_PARTITIONS: u32 = 32;
    match chip {
        0x132..=0x13F => {
            let size = registers.read(0x10_0CE0);
            if is_error(size) {
                return None;
            }
            let bytes = u64::from(size >> 4 & 0x3F) << ((size & 0xF) + 20);
            let bytes = if size & 1 << 30 != 0 { bytes / 16 * 15 } else { bytes };
            Some(((bytes >> 20) as u32, true))
        }
        0x120.. => {
            let [groups, each, disabled] = [0x02_2438, 0x02_2458, 0x02_1C14].map(|register| registers.read(register));
            let count = groups.checked_mul(each).filter(|&count| count <= MOST_PARTITIONS)?;
            Some((sum_partitions(registers, 0x90_020C, 0x4000, count, disabled)?, false))
        }
        _ => {
            let [count, disabled] = [0x02_243C, 0x02_2554].map(|register| registers.read(register));
            let count = Some(count).filter(|&count| count <= MOST_PARTITIONS)?;
            Some((sum_partitions(registers, 0x11_020C, 0x1000, count, disabled)?, false))
        }
    }
}
