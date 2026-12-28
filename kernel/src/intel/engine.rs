use intel::commands::{NOTHING, finish, forget, reset_streams, run, use_context, use_tables};
use intel::registers::*;
use intel::tables::PAGE;

use super::{Card, Context, WAITING};
use crate::shared::Buffer;
use crate::timer::Deadline;
use crate::{log, task, timer};

const RING_BYTES: usize = 64 * 1024;
const NUMBER: usize = 0;
const SCRATCH: usize = 64;
const LONGEST_MS: u64 = 3000;
const SHORT_MS: u64 = 100;

pub struct Engine {
    card: &'static Card,
    ring: Buffer,
    ring_address: u32,
    status_address: u32,
    notes: Buffer,
    notes_address: u32,
    tail: usize,
    number: u32,
    current: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Stopped;

impl Engine {
    pub fn new(card: &'static Card) -> Option<Self> {
        let (ring, status, notes) =
            (Buffer::new(RING_BYTES)?, Buffer::new(PAGE as usize)?, Buffer::new(PAGE as usize)?);
        let ring_address = card.map_run(ring.address(), RING_BYTES as u64)?;
        let status_address = card.map_run(status.address(), PAGE)?;
        let notes_address = card.map_run(notes.address(), PAGE)?;
        card.flush_entries();
        let mut engine =
            Self { card, ring, ring_address, status_address, notes, notes_address, tail: 0, number: 0, current: 0 };
        [RESET_RENDER, RESET_ALL].into_iter().find_map(|domain| engine.start(domain))?;
        Some(engine)
    }

    fn start(&mut self, domain: u32) -> Option<()> {
        let card = self.card;
        card.write(RESET, domain);
        card.wait_for(RESET, domain, 0)?;
        SETTINGS.into_iter().for_each(|(register, value)| card.write(register, value));
        card.write(THREADS, card.read(THREADS) & !COUNTS_VERTICES_TWICE);
        card.write(TABLE_WALKS, card.read(TABLE_WALKS) | TABLE_WALKS_USE_CACHE);
        card.write(TABLE_CACHE_LINES, card.read(TABLE_CACHE_LINES) | WHOLE_TABLE_CACHE_LINES);
        card.write(MODE, set(STOPS));
        card.wait_for(MODE, IS_IDLE, IS_IDLE)?;
        for register in [CONTROL, HEAD, TAIL] {
            card.write(register, 0);
        }
        card.write(STATUS_PAGE, self.status_address);
        // It remembers where pages were, also those of a kernel that ran before.
        card.write(INSTRUCTION_MODE, set(INVALIDATES_TABLES | FLUSHES));
        card.wait_for(INSTRUCTION_MODE, FLUSHES, 0)?;
        card.write(INTERRUPTS_IN_STATUS_PAGE, u32::MAX);
        card.write(INTERRUPT_MASK, !END_OF_COMMANDS);
        card.write(GRAPHICS_MODE, set(USES_OWN_TABLES));
        card.write(START, self.ring_address);
        card.write(CONTROL, (RING_BYTES as u32 - PAGE as u32) | CONTROL_IS_VALID);
        card.write(MODE, clear(STOPS));
        (self.tail, self.current) = (0, 0);
        let result = self.send(&[]);
        if result.is_err() {
            self.report(0);
        }
        result.ok()
    }

    fn start_again(&mut self) {
        if [RESET_RENDER, RESET_ALL].into_iter().find_map(|domain| self.start(domain)).is_none() {
            log!("[intel] the engine does not start again");
        }
    }

    fn put(&mut self, words: &[u32]) {
        for &word in words {
            self.ring.write(self.tail, word);
            self.tail = (self.tail + size_of::<u32>()) % RING_BYTES;
        }
    }

    /// A command may not go on at the start of the ring.
    fn make_room(&mut self) {
        const MOST_BYTES: usize = 512;
        while RING_BYTES - self.tail < MOST_BYTES {
            self.put(&[NOTHING, NOTHING]);
            if self.tail == 0 {
                break;
            }
        }
    }

    fn send(&mut self, parts: &[&[u32]]) -> Result<(), Stopped> {
        self.make_room();
        parts.iter().for_each(|part| self.put(part));
        self.number = self.number.wrapping_add(1);
        self.put(&finish(self.notes_address + NUMBER as u32, self.number));
        self.card.write(TAIL, self.tail as u32);
        self.wait()
    }

    fn wait(&self) -> Result<(), Stopped> {
        const SPIN_NS: u64 = 20_000;
        const LOOK_AGAIN_MS: u64 = 10;
        let (start, end) = (timer::ns(), Deadline::after_ms(LONGEST_MS));
        let is_done = || self.notes.read::<u32>(NUMBER) == self.number;
        while !is_done() {
            if end.is_over() {
                return Err(Stopped);
            }
            if timer::ns() - start < SPIN_NS {
                core::hint::spin_loop();
                continue;
            }
            WAITING.lock().join();
            if !is_done() {
                task::sleep_until_woken(LOOK_AGAIN_MS);
            }
            WAITING.lock().leave();
        }
        Ok(())
    }

    fn switch_to(&mut self, context: &Context) -> Result<(), Stopped> {
        let (is_current, has_new_tables) = (self.current == context.number, context.space.take_news());
        let scratch = self.notes_address + SCRATCH as u32;
        let tables = use_tables(context.space.base(), scratch);
        if is_current {
            return if has_new_tables { self.send(&[&tables, &forget(scratch)]) } else { Ok(()) };
        }
        let image = use_context(context.image, !context.has_run.replace(true));
        self.send(&[&tables, &forget(scratch), &image])?;
        self.current = context.number;
        Ok(())
    }

    pub fn run(&mut self, context: &Context, batch: u32, resets_streams: bool) -> Result<(), Stopped> {
        let scratch = self.notes_address + SCRATCH as u32;
        let streams = reset_streams();
        self.card.hurry();
        let first: &[u32] = if resets_streams { &streams } else { &[] };
        let result = self.switch_to(context).and_then(|()| self.send(&[&forget(scratch), first, &run(batch)]));
        if result.is_err() {
            self.report(batch);
            self.start_again();
        }
        result
    }

    /// The engine writes the state of its last context to memory when it takes the next one.
    pub fn leave(&mut self, context: u32, for_another: &Context) {
        if self.current == context && self.switch_to(for_another).is_err() {
            self.start_again();
        }
    }

    fn report(&self, batch: u32) {
        let [head, address, bad_at, bad, errors, fault, done] =
            [HEAD, ADDRESS_NOW, BAD_INSTRUCTION_ADDRESS, BAD_INSTRUCTION, ERRORS, PAGE_FAULT, UNITS_DONE]
                .map(|register| self.card.read(register));
        log!(
            "[intel] a batch at {batch:#x} does not end: number {} of {}, head {head:#x} of {:#x}, at {address:#x}, \
             instruction {bad:#x} at {bad_at:#x}, errors {errors:#x}, fault {fault:#x}, units {done:#x}",
            self.notes.read::<u32>(NUMBER),
            self.number,
            self.tail
        );
    }
}

impl Card {
    pub fn wait_for(&self, register: u32, mask: u32, wanted: u32) -> Option<()> {
        let end = Deadline::after_ms(SHORT_MS);
        while self.read(register) & mask != wanted {
            if end.is_over() {
                log!("[intel] register {register:#x} stays at {:#x}", self.read(register));
                return None;
            }
            core::hint::spin_loop();
        }
        Some(())
    }
}
