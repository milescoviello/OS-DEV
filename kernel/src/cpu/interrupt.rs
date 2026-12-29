use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU32, AtomicU64, Ordering::*};

use super::lockup::{self, Look};
use super::{MOST_CPUS, fault, io_apic, local_apic, pic, this, vectors};
use crate::cpu::Registers;
use crate::lock::NoInterrupts;
use crate::memory::flush;
use crate::processes::Process;
use crate::signals::{self, timers};
use crate::timer::pit;
use crate::{acpi, native_calls, serial, task, timer};

pub type Handler = Option<unsafe extern "C" fn(registers: *mut Registers)>;

pub const SYSTEM_CALL: usize = 0x80;
pub const WAKE: usize = 0x40;
pub const FLUSH_MAPPINGS: usize = 0x41;
pub const CPU_TIMER: usize = 0x42;
pub const RESCHEDULE: usize = 0x43;
pub const SPURIOUS: usize = 0xFF;
pub const NON_MASKABLE: usize = 2;

const EXCEPTIONS: usize = 32;
const LINES: usize = 16;
pub const FIRST_MESSAGE: usize = 144;
pub const MESSAGES: usize = 16;

const CPU_TICKS_PER_TICK: u8 = 10;

struct Source {
    handler: AtomicPtr<()>,
    count: AtomicU64,
}

impl Source {
    const fn unused() -> Self {
        Self { handler: AtomicPtr::new(core::ptr::null_mut()), count: AtomicU64::new(0) }
    }

    fn install(&self, handler: Handler) {
        let handler = handler.map_or(core::ptr::null_mut(), |handler| handler as *mut ());
        self.handler.store(handler, Release);
    }

    fn count(&self) {
        self.count.fetch_add(1, Relaxed);
    }

    fn handle(&self, registers: &mut Registers) {
        // SAFETY: `install` stored an `Handler`, whose `None` is a null pointer.
        let handler = unsafe { core::mem::transmute::<*mut (), Handler>(self.handler.load(Acquire)) };
        if let Some(handler) = handler {
            // SAFETY: a driver installed it for this interrupt.
            unsafe { handler(registers) };
        }
    }
}

static LINE_SOURCES: [Source; LINES] = [const { Source::unused() }; LINES];
static MESSAGE_SOURCES: [Source; MESSAGES] = [const { Source::unused() }; MESSAGES];
static LINES_ON_IO_APIC: AtomicU32 = AtomicU32::new(0);
static IS_LEAVING: AtomicBool = AtomicBool::new(false);
static CPU_TICKS: [AtomicU8; MOST_CPUS] = [const { AtomicU8::new(0) }; MOST_CPUS];

pub fn used_vectors() -> impl Iterator<Item = usize> {
    (0..EXCEPTIONS + LINES)
        .chain([WAKE, FLUSH_MAPPINGS, CPU_TIMER, RESCHEDULE, SYSTEM_CALL, SPURIOUS])
        .chain(FIRST_MESSAGE..FIRST_MESSAGE + MESSAGES)
}

pub fn is_from_ring_3(registers: &Registers) -> bool {
    registers.cs & 3 == 3
}

pub fn install_line(line: u8, handler: Handler) {
    if let Some(source) = LINE_SOURCES.get(usize::from(line)) {
        source.install(handler);
        pic::unmask(line);
    }
}

fn message_source(vector: usize) -> Option<&'static Source> {
    MESSAGE_SOURCES.get(vector.checked_sub(FIRST_MESSAGE)?)
}

pub fn install_message(vector: usize, handler: Handler) {
    if let Some(source) = message_source(vector) {
        source.install(handler);
    }
}

pub fn message_count(vector: usize) -> u64 {
    message_source(vector).map_or(0, |source| source.count.load(Relaxed))
}

pub fn is_on_io_apic(line: u8) -> bool {
    LINES_ON_IO_APIC.load(Relaxed) >> line & 1 != 0
}

/// The interrupt is acknowledged before the scheduler runs, because another task may continue here for a long time.
fn cpu_tick(registers: &mut Registers) {
    local_apic::acknowledge();
    if !local_apic::rings_as_usual() {
        task::wake_sleepers_at_ring();
        signals::deliver_pending(registers);
        return;
    }
    task::wake_sleepers();
    serial::fill_port();
    let ticks = &CPU_TICKS[this()];
    let is_whole_tick = ticks.load(Relaxed) + 1 >= CPU_TICKS_PER_TICK;
    ticks.store(if is_whole_tick { 0 } else { ticks.load(Relaxed) + 1 }, Relaxed);
    if is_whole_tick {
        task::count_tick(timer::TICK_MS, is_from_ring_3(registers));
        timers::tick_limit();
        timers::tick_countdowns();
    }
    task::tick();
    signals::deliver_pending(registers);
}

fn line_interrupt(line: u8, registers: &mut Registers) {
    let source = &LINE_SOURCES[usize::from(line)];
    source.count();
    if is_on_io_apic(line) {
        local_apic::acknowledge();
    } else {
        pic::acknowledge(line);
    }
    source.handle(registers);
    signals::deliver_pending(registers);
}

pub unsafe extern "C" fn dispatch(registers: &mut Registers) {
    let vector = registers.int_no as usize;
    // SAFETY: each call is the C handler for this vector, and `registers` are what the interrupt returns to.
    unsafe {
        if vector == NON_MASKABLE {
            if crate::console::is_panicking() {
                super::halt();
            }
            match lockup::look() {
                Look::Ticks => return,
                Look::IsStuck => fault::in_kernel(registers),
                Look::IsOff => {}
            }
        }
        if vector >= EXCEPTIONS && IS_LEAVING.load(Relaxed) {
            return local_apic::acknowledge();
        }
        if is_from_ring_3(registers)
            && let Some(task) = task::current().as_mut()
        {
            task.uframe = registers;
        }
        match vector {
            SYSTEM_CALL if Process::current().is_some_and(Process::is_linux) => {
                fault::refuse_instruction(registers, SYSTEM_CALL)
            }
            SYSTEM_CALL => native_calls::handle(registers),
            WAKE => local_apic::acknowledge(),
            FLUSH_MAPPINGS => {
                flush::pay();
                local_apic::acknowledge();
            }
            RESCHEDULE => {
                local_apic::acknowledge();
                local_apic::is_awake();
                task::reschedule();
                signals::deliver_pending(registers);
            }
            CPU_TIMER => cpu_tick(registers),
            FIRST_MESSAGE.. if vector < FIRST_MESSAGE + MESSAGES => {
                let source = &MESSAGE_SOURCES[vector - FIRST_MESSAGE];
                source.count();
                source.handle(registers);
                local_apic::acknowledge();
            }
            0..EXCEPTIONS => fault::handle(registers),
            _ if vector < EXCEPTIONS + LINES => line_interrupt((vector - EXCEPTIONS) as u8, registers),
            _ => {}
        }
    }
}

pub fn disable() {
    // SAFETY: the caller turns them on again or never needs them.
    unsafe { asm!("cli", options(nomem, nostack)) }
}

/// The next kernel would acknowledge an interrupt that is still pending at the other controller, and then get none of
/// that priority any more.
pub fn take_the_last() {
    const LONG_ENOUGH_US: u32 = 100;
    IS_LEAVING.store(true, Relaxed);
    // SAFETY: from here on every interrupt is only acknowledged.
    unsafe { asm!("sti", options(nomem, nostack)) };
    pit::wait_us(LONG_ENOUGH_US);
    disable();
}

#[derive(Clone, Copy)]
enum Bus {
    Isa,
    Pci,
}

fn move_to_io_apic(line: u8, bus: Bus) {
    if usize::from(line) >= LINES || !io_apic::is_present() {
        return;
    }
    let (input, flags) = acpi::input_of_line(line).unwrap_or((line.into(), 0));
    let (polarity, trigger) = (flags & 3, flags >> 2 & 3);
    let (is_active_low, is_level) = match bus {
        Bus::Isa => (polarity == 3, trigger == 3),
        Bus::Pci => (polarity != 1, trigger != 1),
    };
    let _interrupts = NoInterrupts::new();
    LINES_ON_IO_APIC.fetch_or(1 << line, Relaxed);
    pic::mask(line);
    io_apic::route(input, (EXCEPTIONS + usize::from(line)) as u8, is_active_low, is_level);
}

pub fn move_isa_line_to_io_apic(line: u8) {
    move_to_io_apic(line, Bus::Isa);
}

pub fn move_pci_line_to_io_apic(line: u8) {
    move_to_io_apic(line, Bus::Pci);
}

pub fn count_of_line(line: usize) -> u64 {
    LINE_SOURCES[line].count.load(Relaxed)
}

pub fn irq_install_handler(line: u8, handler: Handler) {
    install_line(line, handler)
}

pub fn start() {
    vectors::fill();
    pic::start();
}
