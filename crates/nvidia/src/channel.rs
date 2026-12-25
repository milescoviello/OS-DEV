use crate::engines::CopyEngine;
use crate::memory::{BASE, PAGE, VideoMemory, flush, forget_old_pages, is_flushed};
use crate::registers::{Registers, say};

const CONTEXT: u32 = 0x1_0000;
const PROGRESS: u32 = 0x1_1000;
const RUN_LIST: u32 = 0x1_2000;
const QUEUE: u32 = 0x1_3000;
const COMMANDS: u32 = 0x1_4000;
const SEMAPHORE: u32 = 0x1_5000;
const END: u32 = 0x2_0000;
const COPY_COMMANDS: u32 = 0x6_0000;
const SOURCE: u32 = 0x10_0000;
const TARGET: u32 = 0x18_0000;
const COPY_BYTES: u32 = 0x8_0000;
const COPIES: u32 = 128;
const SAMPLE_STEP: usize = 0x4000 - 4;

const FETCHED: u32 = PROGRESS + 0x88;
const DOORBELL: u32 = PROGRESS + 0x8C;
const NOT_WRITTEN: u32 = 0xDEAD_DEAD;
const WRITTEN: u32 = 0xFACE_1030;
const COPIED: u32 = 0xCE0D_A7A0;

const HOST: u32 = 0;
const COPY: u32 = 4;
const COPY_CLASS: u32 = 0xC0B5;
const SET_CLASS: u32 = 0x000;
const WRITE_SEMAPHORE: u32 = 0x010;
const LAUNCH: u32 = 0x300;
const COPY_PLACES: u32 = 0x400;
const RELEASES_WHEN_IDLE: u32 = 0x0100_0002;
const COPIES_LINES: u32 = 0x386;

const ENGINES: u32 = 0x00_0200;
const READERS: u32 = 0x00_0204;
const INTERRUPTS: u32 = 0x00_2100;
const PROGRESS_WINDOW: u32 = 0x00_2254;
const LIST_PLACE: u32 = 0x00_2270;
const LIST_START: u32 = 0x00_2274;
const LIST_STATE: u32 = 0x00_2284;
const LIST_IS_PENDING: u32 = 1 << 20;
const LISTS_STOPPED: u32 = 0x00_2630;
const LIST_ERRORS: u32 = 0x00_2A04;
const CHANNEL: u32 = 0x80_0000;
const CHANNEL_STATE: u32 = 0x80_0004;
const STARTS_CHANNEL: u32 = 0x400;
const STOPS_CHANNEL: u32 = 0x800;
const HAS_SCHEDULER: u32 = 1 << 8;
const MOST_READERS: u32 = 16;
const MOST_MS: u32 = 2000;

fn method(engine: u32, method: u32, count: u32) -> u32 {
    1 << 29 | count << 16 | engine << 13 | method >> 2
}

fn method_with_value(engine: u32, method: u32, value: u32) -> u32 {
    1 << 31 | value << 16 | engine << 13 | method >> 2
}

fn semaphore(value: u32) -> [u32; 5] {
    [method(HOST, WRITE_SEMAPHORE, 4), 0, SEMAPHORE, value, RELEASES_WHEN_IDLE]
}

fn context(engine: u32) -> [(u32, u32); 15] {
    const ENTRIES_LOG_2: u32 = 9;
    [
        (0x08, BASE + PROGRESS),
        (0x0C, 0),
        (0x10, 0xFACE),
        (0x30, 0xFFFF_F902),
        (0x48, QUEUE),
        (0x4C, ENTRIES_LOG_2 << 16),
        (0x84, 0x2040_0000),
        (0x94, 0x3000_0000 | engine),
        (0x9C, 0x100),
        (0xAC, 0x1F),
        (0xE4, 0),
        (0xE8, 0),
        (0xB8, 0xF800_0000),
        (0xF8, 0x1000_3080),
        (0xFC, 0x1000_0010),
    ]
}

fn start_readers(registers: &mut Registers, engine: &CopyEngine) {
    let engines = HAS_SCHEDULER | engine.reset.map_or(0, |bit| 1 << bit);
    registers.change(ENGINES, 0, engines);
    registers.write(READERS, 1u32.checked_shl(engine.readers).unwrap_or(0).wrapping_sub(1));
    for number in 0..engine.readers.min(MOST_READERS) {
        let reader = 0x04_0000 + number * 0x2000;
        registers.change(reader + 0x13C, 0x1000_0100, 0);
        registers.write(reader + 0x108, u32::MAX);
        registers.write(reader + 0x148, u32::MAX);
        registers.write(reader + 0x12C, 1_000_000);
    }
    registers.change(LIST_ERRORS, 0, 0xBFFF_FFFF);
    registers.write(INTERRUPTS, u32::MAX);
}

fn build(registers: &mut Registers, window: u64) {
    const TIME_SLICE: u32 = 128 << 18 | 3 << 14;
    let mut memory = VideoMemory::open(registers);
    memory.clear(BASE + CONTEXT, SEMAPHORE + PAGE - CONTEXT);
    memory.write(BASE + SEMAPHORE, NOT_WRITTEN);
    let commands = semaphore(WRITTEN);
    memory.write_all(BASE + COMMANDS, commands);
    memory.write_all(BASE + QUEUE, [COMMANDS, (commands.len() as u32) << 10]);
    context(1).into_iter().for_each(|(offset, value)| memory.write(BASE + CONTEXT + offset, value));
    memory.write_context(BASE + CONTEXT, window);
    memory.write_all(BASE + RUN_LIST, [1 << 26 | TIME_SLICE | 0x2000, 0, 0, (BASE + CONTEXT) >> 12]);
    memory.map_to_same_place(CONTEXT, END);
}

fn enable(registers: &mut Registers, run_list: u32) {
    registers.write(PROGRESS_WINDOW, 1 << 28 | PROGRESS >> 12);
    registers.write(CHANNEL, 1 << 31 | (BASE + CONTEXT) >> 12);
    registers.change(CHANNEL_STATE, 0, STARTS_CHANNEL);
    registers.change(LISTS_STOPPED, 1 << run_list, 0);
    registers.write(LIST_PLACE, (BASE + RUN_LIST) >> 12);
    registers.write(LIST_START, run_list << 20 | 2);
    if !registers.wait_for(LIST_STATE + run_list * 8, LIST_IS_PENDING, 0, MOST_MS) {
        say!(registers, "run list {run_list} is still pending");
    }
}

/// A channel on a copy engine's own run list needs no firmware.
pub fn check(registers: &mut Registers, engine: &CopyEngine, window: u64) {
    start_readers(registers, engine);
    build(registers, window);
    forget_old_pages(registers);
    enable(registers, engine.run_list);
    registers.card.write_memory(DOORBELL, 1);
    flush(registers);
    is_flushed(registers);
    let is_done = registers.poll(MOST_MS, |registers| {
        registers.card.read_memory(SEMAPHORE) == WRITTEN && registers.card.read_memory(FETCHED) == 1
    });
    if is_done {
        say!(registers, "the card runs commands from a channel");
        measure_copies(registers);
    } else {
        report_failure(registers, engine);
    }
    registers.change(CHANNEL_STATE, 0, STOPS_CHANNEL);
}

fn report_failure(registers: &mut Registers, engine: &CopyEngine) {
    let reader = 0x04_0000 + engine.reader.unwrap_or(0) * 0x2000;
    let state = [CHANNEL_STATE, INTERRUPTS, reader + 0x108, reader + 0x148].map(|register| registers.read(register));
    let semaphore = registers.card.read_memory(SEMAPHORE);
    say!(registers, "the channel does not run: semaphore {semaphore:#010x}, state and interrupts {state:x?}");
}

fn build_copies(registers: &mut Registers) {
    const LINE: u32 = PAGE;
    let mut memory = VideoMemory::open(registers);
    memory.map_to_same_place(SOURCE, TARGET + COPY_BYTES);
    memory.map_to_same_place(COPY_COMMANDS, COPY_COMMANDS + 2 * PAGE);
    for offset in (0..COPY_BYTES).step_by(4) {
        memory.write(BASE + SOURCE + offset, 0xA500_0000 ^ offset);
        memory.write(BASE + TARGET + offset, 0x1111_1111);
    }
    memory.write(BASE + SEMAPHORE, NOT_WRITTEN);
    let copy = [
        method(COPY, COPY_PLACES, 8),
        0,
        SOURCE,
        0,
        TARGET,
        LINE,
        LINE,
        LINE,
        COPY_BYTES / LINE,
        method_with_value(COPY, LAUNCH, COPIES_LINES),
    ];
    let copies = (0..COPIES).flat_map(|_| copy);
    let commands = [method(COPY, SET_CLASS, 1), COPY_CLASS].into_iter().chain(copies).chain(semaphore(COPIED));
    let count = 2 + COPIES * copy.len() as u32 + semaphore(COPIED).len() as u32;
    memory.write_all(BASE + COPY_COMMANDS, commands);
    memory.write_all(BASE + QUEUE + 8, [COPY_COMMANDS, count << 10]);
}

fn measure_copies(registers: &mut Registers) {
    const MOST_LOOKS: u32 = 5000;
    const READS_BETWEEN_LOOKS: u32 = 20;
    build_copies(registers);
    forget_old_pages(registers);
    let start = registers.card.microseconds();
    registers.card.write_memory(DOORBELL, 2);
    flush(registers);
    let is_done = (0..MOST_LOOKS).any(|_| {
        let is_done = registers.card.read_memory(SEMAPHORE) == COPIED;
        if !is_done {
            for _ in 0..READS_BETWEEN_LOOKS {
                registers.read(crate::IDENTITY);
            }
        }
        is_done
    });
    let microseconds = registers.card.microseconds().wrapping_sub(start).max(1);
    let mut memory = VideoMemory::open(registers);
    let samples = (0..COPY_BYTES).step_by(SAMPLE_STEP);
    let wrong = samples.filter(|offset| memory.read(BASE + TARGET + offset) != 0xA500_0000 ^ offset).count();
    drop(memory);
    if is_done && wrong == 0 {
        let speed = u64::from(COPIES) * u64::from(COPY_BYTES) / microseconds;
        say!(registers, "the copy engine copies {speed} MB/s");
    } else {
        say!(registers, "the copies failed: finished {is_done}, {wrong} samples wrong");
    }
}
