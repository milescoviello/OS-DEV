mod engine;
mod space;

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::Cell;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

use intel::places::Places;
use intel::registers::*;
use intel::tables::{PAGE, entry};

use engine::Engine;
pub use engine::Stopped;
use space::Space;

use crate::cpu::{Registers, msi};
use crate::lock::{Lock, TaskLock};
use crate::memory::frames::Frame;
use crate::once::Once;
use crate::pci::{self, Device};
use crate::render_node::Buffer;
use crate::shared::Shared;
use crate::task::Task;
use crate::wait::Waiters;
use crate::{log, timer};

const DISPLAY: u8 = 0x03;
const REGISTER_BYTES: u64 = 4 << 20;
const ENTRIES_AT: usize = 2 << 20;
/// The firmware's picture is at the start of the global table, and the display goes on reading it from there.
const OWN_PART: core::ops::Range<u64> = 1 << 30..2 << 30;
const IMAGE_PAGES: usize = 20;
const MHZ: u32 = 50;

pub static IS_LEFT_ALONE: AtomicBool = AtomicBool::new(false);

pub struct Card {
    pub device: Device,
    registers: Shared,
    places: Lock<Places>,
    slowest: u32,
    fastest: u32,
}

pub struct Started {
    pub card: &'static Card,
    engine: TaskLock<Engine>,
    idle: Context,
}

// SAFETY: the context that nobody else has is only used while the engine is locked.
unsafe impl Sync for Started {}

struct Bound {
    buffer: Arc<Buffer>,
    start: u64,
}

pub struct Context {
    number: u32,
    space: Space,
    image: u32,
    _pages: Vec<Frame>,
    has_run: Cell<bool>,
    bound: Vec<Bound>,
}

static STARTED: Once<Option<Started>> = Once::new();
static CARD: Once<&'static Card> = Once::new();
static WAITING: Lock<Waiters> = Lock::new(Waiters::new());
static LAST_USED_MS: AtomicU64 = AtomicU64::new(0);

pub fn forget(task: *mut Task) {
    WAITING.lock().forget(task);
}

unsafe extern "C" fn has_finished(_: *mut Registers) {
    if let Some(card) = CARD.done() {
        card.write(ENGINE_INTERRUPTS, card.read(ENGINE_INTERRUPTS));
        WAITING.lock().wake();
    }
}

pub fn stop() {
    if let Some(card) = CARD.done() {
        card.write(MODE, set(STOPS));
        _ = card.wait_for(MODE, IS_IDLE, IS_IDLE);
        card.write(CONTROL, 0);
    }
}

/// An idle engine takes less power when its clock is slow.
pub fn rest() {
    const PAUSE_MS: u64 = 1000;
    let last = LAST_USED_MS.load(Relaxed);
    if last != 0 && timer::ms() > last + PAUSE_MS && LAST_USED_MS.swap(0, Relaxed) != 0 {
        CARD.done().into_iter().for_each(|card| card.write(WANTED_FREQUENCY, card.slowest << 24));
    }
}

fn is_haswell(id: u32) -> bool {
    matches!(id >> 8, 0x04 | 0x0A | 0x0C | 0x0D) && id & 0xC0 == 0
}

/// Programs only see it when it runs.
pub fn device() -> Option<Device> {
    started().map(|started| started.card.device)
}

fn look_for() -> Option<Device> {
    const INTEL: u32 = 0x8086;
    let is_it = |found: &&pci::Found| {
        let ids = pci::of(found).read(0);
        ids & 0xFFFF == INTEL && is_haswell(ids >> 16) && pci::of(found).read(8) >> 24 == u32::from(DISPLAY)
    };
    pci::found().iter().find(is_it).map(pci::of)
}

pub fn started() -> Option<&'static Started> {
    if IS_LEFT_ALONE.load(Relaxed) { None } else { STARTED.get(start).as_ref() }
}

fn start() -> Option<Started> {
    let device = look_for()?;
    let start = device.memory_64(0)?;
    device.let_it_use_memory();
    // SAFETY: these are the registers and the global table of the graphics processor, which only this module changes. The
    // part that the firmware set up for the display is left alone.
    let registers = unsafe { Shared::registers(start..start + REGISTER_BYTES) };
    let limits = registers.read::<u32>(FREQUENCY_LIMITS as usize);
    let (slowest, fastest) = (limits >> 16 & 0xFF, limits & 0xFF);
    let places = Lock::new(Places::new(OWN_PART));
    let card: &'static Card = Box::leak(Box::new(Card { device, registers, places, slowest, fastest }));
    card.write(WAKE, set(WAKE_FOR_KERNEL));
    card.wait_for(IS_AWAKE, WAKE_FOR_KERNEL, WAKE_FOR_KERNEL)?;
    card.write(SLEEP_CONTROL, 0);
    CARD.get(|| card);
    card.take_interrupts();
    card.write(FREQUENCY_BOUNDS, fastest << 24 | slowest << 16);
    card.write(FREQUENCY_CONTROL, FREQUENCY_IS_CONTROLLED);
    let engine = Engine::new(card);
    let Some(engine) = engine else {
        log!("[intel] the graphics processor does not start");
        return None;
    };
    let idle = Context::new(card)?;
    log!(
        "[ ok ] graphics processor {:04x} runs its commands, at {} to {} MHz",
        device.read(0) >> 16,
        slowest * MHZ,
        fastest * MHZ
    );
    Some(Started { card, engine: TaskLock::new(engine), idle })
}

impl Card {
    pub fn read(&self, register: u32) -> u32 {
        self.registers.read(register as usize)
    }

    fn write(&self, register: u32, value: u32) {
        self.registers.write(register as usize, value);
    }

    fn take_interrupts(&self) {
        self.write(DISPLAY_INTERRUPT_MASK, u32::MAX);
        self.write(ENGINE_INTERRUPTS, u32::MAX);
        self.write(ENGINE_INTERRUPT_MASK, !END_OF_COMMANDS);
        self.write(ENGINE_INTERRUPTS_ON, END_OF_COMMANDS);
        self.write(INTERRUPTS_ON, ALL_INTERRUPTS);
        if msi::connect_only(self.device, Some(has_finished)).is_none() {
            log!("[intel] no interrupts, so programs wait a little longer");
        }
    }

    fn hurry(&self) {
        if LAST_USED_MS.swap(timer::ms().max(1), Relaxed) == 0 {
            self.write(WANTED_FREQUENCY, self.fastest << 24);
        }
    }

    fn write_entry(&self, index: u32, value: u32) {
        self.registers.write(ENTRIES_AT + index as usize * size_of::<u32>(), value);
    }

    fn flush_entries(&self) {
        self.write(FLUSH_GLOBAL_TABLE, 1);
        self.read(FLUSH_GLOBAL_TABLE);
    }

    /// A directory starts at a cache line.
    fn take_entries(&self, count: u64) -> Option<u32> {
        const ALIGN: u64 = 16 * PAGE;
        Some((self.places.lock().take(count * PAGE, ALIGN)? / PAGE) as u32)
    }

    fn give_back_entries(&self, first: u32) {
        self.places.lock().give_back(u64::from(first) * PAGE);
    }

    fn map_all(&self, frames: impl ExactSizeIterator<Item = u64>) -> Option<u32> {
        let first = self.take_entries(frames.len() as u64)?;
        (first..).zip(frames).for_each(|(index, frame)| self.write_entry(index, entry(frame)));
        self.flush_entries();
        Some(first * PAGE as u32)
    }

    fn map_run(&self, start: u64, bytes: u64) -> Option<u32> {
        self.map_all((0..(bytes / PAGE) as usize).map(|page| start + page as u64 * PAGE))
    }
}

impl Context {
    pub fn new(card: &'static Card) -> Option<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let mut pages = Vec::new();
        pages.try_reserve_exact(IMAGE_PAGES).ok()?;
        for _ in 0..IMAGE_PAGES {
            pages.push(Frame::zeroed()?);
        }
        let image = card.map_all(pages.iter().map(Frame::address))?;
        let (number, space) = (NEXT.fetch_add(1, Relaxed), Space::new(card)?);
        Some(Self { number, space, image, _pages: pages, has_run: Cell::new(false), bound: Vec::new() })
    }

    /// The buffer keeps its address until the program gives it up.
    pub fn address_of(&mut self, buffer: &Arc<Buffer>, align: u64) -> Option<u64> {
        let key = |bound: &Bound| Arc::as_ptr(&bound.buffer).addr();
        match self.bound.binary_search_by_key(&Arc::as_ptr(buffer).addr(), key) {
            Ok(index) if self.bound[index].start.is_multiple_of(align.max(1)) => Some(self.bound[index].start),
            Ok(_) => {
                self.forget(buffer);
                self.address_of(buffer, align)
            }
            Err(index) => {
                self.bound.try_reserve(1).ok()?;
                let start = self.space.map(buffer.pages(), align)?;
                self.bound.insert(index, Bound { buffer: buffer.clone(), start });
                Some(start)
            }
        }
    }

    pub fn forget(&mut self, buffer: &Arc<Buffer>) {
        if let Some(index) = self.bound.iter().position(|bound| Arc::ptr_eq(&bound.buffer, buffer)) {
            let Bound { buffer, start } = self.bound.remove(index);
            self.space.unmap(start, buffer.pages().len());
        }
    }
}

impl Started {
    pub fn run(&self, context: &Context, batch: u32, resets_streams: bool) -> Result<(), Stopped> {
        self.engine.lock().run(context, batch, resets_streams)
    }

    pub fn time(&self) -> u64 {
        let [low, high] = [TIME, TIME + 4].map(|register| u64::from(self.card.read(register)));
        high << 32 | low
    }

    pub fn end(&self, context: Context) {
        self.engine.lock().leave(context.number, &self.idle);
        self.card.give_back_entries(context.image / PAGE as u32);
    }

    /// Whether the memory's two channels are mixed in a way that programs have to undo.
    pub fn swizzles(&self) -> bool {
        self.card.read(DISPLAY_CONTROL) & DISPLAY_SWIZZLES != 0
    }
}
