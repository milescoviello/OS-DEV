use core::arch::asm;
use core::ffi::c_int;
use core::sync::atomic::{AtomicPtr, AtomicU8, AtomicU32, AtomicU64, Ordering::*};

use capi::export;

use super::{MOST_CPUS, fault, io_apic, pic, this, vectors};
use crate::bindings::{self, irq_handler_fn, registers};
use crate::timer;

pub const SYSTEM_CALL: usize = 0x80;
const WAKE: usize = 0x40;
const FLUSH_MAPPINGS: usize = 0x41;
const CPU_TIMER: usize = 0x42;
const RESCHEDULE: usize = 0x43;
const SPURIOUS: usize = 0xFF;
const NON_MASKABLE: usize = 2;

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

    fn install(&self, handler: irq_handler_fn) {
        let handler = handler.map_or(core::ptr::null_mut(), |handler| handler as *mut ());
        self.handler.store(handler, Release);
    }

    fn count(&self) {
        self.count.fetch_add(1, Relaxed);
    }

    fn handle(&self, registers: &mut registers) {
        // SAFETY: `install` stored an `irq_handler_fn`, whose `None` is a null pointer.
        let handler = unsafe { core::mem::transmute::<*mut (), irq_handler_fn>(self.handler.load(Acquire)) };
        if let Some(handler) = handler {
            // SAFETY: a driver installed it for this interrupt.
            unsafe { handler(registers) };
        }
    }
}

static LINE_SOURCES: [Source; LINES] = [const { Source::unused() }; LINES];
static MESSAGE_SOURCES: [Source; MESSAGES] = [const { Source::unused() }; MESSAGES];
static LINES_ON_IO_APIC: AtomicU32 = AtomicU32::new(0);
static CPU_TICKS: [AtomicU8; MOST_CPUS] = [const { AtomicU8::new(0) }; MOST_CPUS];

pub fn used_vectors() -> impl Iterator<Item = usize> {
    (0..EXCEPTIONS + LINES)
        .chain([WAKE, FLUSH_MAPPINGS, CPU_TIMER, RESCHEDULE, SYSTEM_CALL, SPURIOUS])
        .chain(FIRST_MESSAGE..FIRST_MESSAGE + MESSAGES)
}

pub fn is_from_ring_3(registers: &registers) -> bool {
    registers.cs & 3 == 3
}

pub fn install_line(line: u8, handler: irq_handler_fn) {
    if let Some(source) = LINE_SOURCES.get(usize::from(line)) {
        source.install(handler);
        pic::unmask(line);
    }
}

pub fn install_message(vector: usize, handler: irq_handler_fn) {
    if let Some(source) = vector.checked_sub(FIRST_MESSAGE).and_then(|index| MESSAGE_SOURCES.get(index)) {
        source.install(handler);
    }
}

fn is_on_io_apic(line: u8) -> bool {
    LINES_ON_IO_APIC.load(Relaxed) >> line & 1 != 0
}

/// The interrupt is acknowledged before the scheduler runs, because another task may continue here for a long time.
fn cpu_tick(registers: &registers) {
    // SAFETY: these are the kernel's own timer hooks, called from the timer interrupt.
    unsafe {
        bindings::lapic_eoi();
        bindings::task_wake_sleepers();
        let ticks = &CPU_TICKS[this()];
        if ticks.load(Relaxed) + 1 < CPU_TICKS_PER_TICK {
            ticks.store(ticks.load(Relaxed) + 1, Relaxed);
            return bindings::sched_tick();
        }
        ticks.store(0, Relaxed);
        bindings::task_cpu_tick(timer::TICK_MS, is_from_ring_3(registers).into());
        bindings::app_alarm_tick();
        bindings::app_cpulimit_tick();
        bindings::sched_tick();
    }
}

fn line_interrupt(line: u8, registers: &mut registers) {
    let source = &LINE_SOURCES[usize::from(line)];
    source.count();
    if is_on_io_apic(line) {
        // SAFETY: this interrupt came through this CPU's own controller.
        unsafe { bindings::lapic_eoi() };
    } else {
        pic::acknowledge(line);
    }
    source.handle(registers);
    // SAFETY: `registers` are what this interrupt returns to.
    unsafe { bindings::app_deliver_pending(registers) };
}

pub unsafe extern "C" fn dispatch(registers: &mut registers) {
    let vector = registers.int_no as usize;
    // SAFETY: each call is the C handler for this vector, and `registers` are what the interrupt returns to.
    unsafe {
        if vector == NON_MASKABLE && crate::console::is_panicking() {
            super::halt();
        }
        if is_from_ring_3(registers)
            && let Some(task) = bindings::task_self().as_mut()
        {
            task.uframe = registers;
        }
        match vector {
            SYSTEM_CALL => bindings::syscall_dispatch(registers),
            WAKE => bindings::lapic_eoi(),
            FLUSH_MAPPINGS => {
                bindings::vmm_tlb_shootdown_ack();
                bindings::lapic_eoi();
            }
            RESCHEDULE => {
                bindings::lapic_eoi();
                bindings::smp_resched_ack(bindings::smp_current_cpu());
                bindings::sched_tick();
            }
            CPU_TIMER => cpu_tick(registers),
            FIRST_MESSAGE.. if vector < FIRST_MESSAGE + MESSAGES => {
                let source = &MESSAGE_SOURCES[vector - FIRST_MESSAGE];
                source.count();
                source.handle(registers);
                bindings::lapic_eoi();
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

pub fn without_interrupts(work: impl FnOnce()) {
    let flags: u64;
    // SAFETY: the flags are put back below.
    unsafe { asm!("pushfq", "pop {}", "cli", out(reg) flags) };
    work();
    // SAFETY: these are the flags from above.
    unsafe { asm!("push {}", "popfq", in(reg) flags) };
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
    let (mut input, mut flags) = (u32::from(line), 0);
    // SAFETY: both pointers are valid for the call.
    unsafe { bindings::acpi_madt_irq_override(line, &raw mut input, &raw mut flags) };
    let (polarity, trigger) = (flags & 3, flags >> 2 & 3);
    let (is_active_low, is_level) = match bus {
        Bus::Isa => (polarity == 3, trigger == 3),
        Bus::Pci => (polarity != 1, trigger != 1),
    };
    without_interrupts(|| {
        LINES_ON_IO_APIC.fetch_or(1 << line, Relaxed);
        pic::mask(line);
        io_apic::route(input, (EXCEPTIONS + usize::from(line)) as u8, is_active_low, is_level);
    });
}

export! {
    fn interrupts_init() {
        vectors::fill();
        pic::start();
    }
    fn interrupts_enable() {
        // SAFETY: the vectors are filled in before the first caller.
        unsafe { asm!("sti", options(nomem, nostack)) }
    }
    fn interrupts_disable() { disable() }
    fn irq_count(line: c_int) -> u64 {
        usize::try_from(line).ok().and_then(|line| LINE_SOURCES.get(line)).map_or(0, |source| source.count.load(Relaxed))
    }
    fn irq_install_handler(line: u8, handler: irq_handler_fn) { install_line(line, handler) }
    fn irq_route_ioapic(line: u8) { move_to_io_apic(line, Bus::Isa) }
    fn irq_route_ioapic_pci(line: u8) { move_to_io_apic(line, Bus::Pci) }
    fn irq_is_ioapic_routed(line: u8) -> c_int { (usize::from(line) < LINES && is_on_io_apic(line)).into() }
    fn msi_irq_count(vector: u8) -> u64 {
        let index = usize::from(vector).checked_sub(FIRST_MESSAGE);
        index.and_then(|index| MESSAGE_SOURCES.get(index)).map_or(0, |source| source.count.load(Relaxed))
    }
}
