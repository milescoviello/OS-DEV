use core::fmt;
use core::hint::black_box;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering::*};

use super::interrupt::{self, NON_MASKABLE, is_from_ring_3};
use super::{faulting_address, gdb, gfni, halt, local_apic, lockup, time_stamp};
use crate::cpu::Registers;
use crate::linux_calls::backtrace;
use crate::linux_calls::record::{self, Of};
use crate::memory::stacks;
use crate::memory::tables;
use crate::processes::{end_by_fault, trace};
use crate::task::thread_pointer::{self, Facts};
use crate::{acpi, console, log, mappings, signals, symbols, task, user};

pub const DEBUG: usize = 1;
pub const BREAKPOINT: usize = 3;
const INVALID_OPCODE: usize = 6;
const DOUBLE_FAULT: usize = 8;
const PAGE_FAULT: usize = 14;

const SINGLE_STEP: u64 = 1 << 8;

const STACK_CANARY: u64 = 0x28;
const READ_STACK_CANARY: [u8; 6] = [0x64, 0x48, 0x8B, 0x04, 0x25, 0x28];
const MOST_REPORTS: u32 = 8;
const NO_CPU: i32 = -1;
const RESTART_DELAY: u64 = 8_000_000_000;

static REPORTS: AtomicU32 = AtomicU32::new(0);
static PANICKING_CPU: AtomicI32 = AtomicI32::new(NO_CPU);
static RESTARTS_AFTER_PANIC: AtomicBool = AtomicBool::new(false);

pub static FAULTS: AtomicU64 = AtomicU64::new(0);
pub static FAULT_CYCLES: AtomicU64 = AtomicU64::new(0);
pub static REPAIRED_FAULTS: AtomicU64 = AtomicU64::new(0);

const NAMES: [&str; 32] = [
    "Divide Error",
    "Debug",
    "Non-Maskable Interrupt",
    "Breakpoint",
    "Overflow",
    "BOUND Range Exceeded",
    "Invalid Opcode",
    "Device Not Available",
    "Double Fault",
    "Coprocessor Segment Overrun",
    "Invalid TSS",
    "Segment Not Present",
    "Stack-Segment Fault",
    "General Protection Fault",
    "Page Fault",
    "Reserved",
    "x87 Floating-Point",
    "Alignment Check",
    "Machine Check",
    "SIMD Floating-Point",
    "Virtualization",
    "Control Protection",
    "Reserved",
    "Reserved",
    "Reserved",
    "Reserved",
    "Reserved",
    "Reserved",
    "Hypervisor Injection",
    "VMM Communication",
    "Security",
    "Reserved",
];

fn print_registers(r: &Registers) {
    log!("  rax={:016x} rbx={:016x} rcx={:016x}", r.rax, r.rbx, r.rcx);
    log!("  rdx={:016x} rsi={:016x} rdi={:016x}", r.rdx, r.rsi, r.rdi);
    log!("  rbp={:016x} rsp={:016x} rip={:016x}", r.rbp, r.rsp, r.rip);
    log!("  r8 ={:016x} r9 ={:016x} r10={:016x}", r.r8, r.r9, r.r10);
    log!("  r11={:016x} r12={:016x} r13={:016x}", r.r11, r.r12, r.r13);
    log!("  r14={:016x} r15={:016x}", r.r14, r.r15);
    log!("  cs={:x} ss={:x} rflags={:016x}", r.cs, r.ss, r.rflags);
}

struct Task;

impl fmt::Display for Task {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        write!(out, "[tid {} '{}']", task::id(), task::name().escape_ascii())
    }
}

/// A read of the stack canary at `fs:0x28` faults when a thread runs without its thread-local storage.
fn print_thread_pointer() {
    let Facts { cpu, live, cached, writer, write, writes } = thread_pointer::facts();
    // SAFETY: the running task stays while its fault is reported.
    let switches = unsafe { task::current().as_ref() }.map_or(0, |task| task.nswitch);
    let saved = thread_pointer::saved();
    log!("[fault]   the thread pointer is saved={saved:#x} live={live:#x} cached={cached:#x} core={cpu}");
    log!(
        "[fault]   tid {writer} wrote it last (write {write} of {writes}); this thread was switched to {switches} times"
    );
}

fn print_code(registers: &Registers, address: u64) {
    let is_mapped = |at: u64| tables::entry(at) & tables::PRESENT != 0;
    let mut code = [0; 16];
    let end = registers.rip.wrapping_add(code.len() as u64 - 1);
    if !is_mapped(registers.rip) || !is_mapped(end) || !user::read(registers.rip, &mut code) {
        return log!("[fault] bytes at rip: NOT MAPPED");
    }
    log!("[fault] bytes at rip:{}", Bytes(&code));
    if registers.int_no as usize == PAGE_FAULT && address == STACK_CANARY && code.starts_with(&READ_STACK_CANARY) {
        log!("[fault] that reads the stack canary with a thread pointer of zero");
        print_thread_pointer();
    }
}

struct Bytes<'a>(&'a [u8]);

impl fmt::Display for Bytes<'_> {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(out, " {byte:02x}"))
    }
}

fn print_system_calls(page_fault: Option<u64>) {
    record::print_recent("this fault", Of::Task(task::id()), 24);
    record::print_recent("this fault", Of::Everyone, 12);
    if let Some(address) = page_fault {
        record::print_changes_of_memory(address);
    }
}

fn repair_page(registers: &Registers, address: u64) -> bool {
    let start = time_stamp();
    let is_repaired = mappings::handle_fault(address, registers.err_code);
    FAULT_CYCLES.fetch_add(time_stamp() - start, Relaxed);
    FAULTS.fetch_add(1, Relaxed);
    REPAIRED_FAULTS.fetch_add(is_repaired.into(), Relaxed);
    is_repaired
}

fn describe(address: u64, page_fault: Option<u64>) {
    mappings::describe(address);
    if let Some(address) = page_fault {
        mappings::describe(address);
    }
}

fn in_program(registers: &mut Registers) {
    let vector = registers.int_no as usize;
    let page_fault = (vector == PAGE_FAULT).then(faulting_address);
    let address = page_fault.unwrap_or(0);
    if page_fault.is_some_and(|address| record::PAGE_FAULTS.measure(|| repair_page(registers, address)))
        || vector == INVALID_OPCODE && gfni::emulate(registers)
    {
        return;
    }
    if signals::show_fault(registers, address) {
        return;
    }
    let (name, error, at) = (NAMES[vector], registers.err_code, registers.rip);
    // SAFETY: the structure is plain numbers.
    let before = unsafe { core::ptr::read(registers) };
    let uses_linux_calls = record::count_made() != 0;
    if signals::deliver_for_fault(registers, address) {
        if REPORTS.try_update(Relaxed, Relaxed, |told| (told < MOST_REPORTS).then_some(told + 1)).is_err() {
            return;
        }
        log!(
            "[fault] {name} (vector {vector}) err={error:#x} at rip={at:#018x} (CR2={address:#018x}) {Task} -- \
             DELIVERED to the process's own handler"
        );
        describe(at, page_fault);
        if page_fault == Some(STACK_CANARY) {
            print_thread_pointer();
        }
        print_registers(&before);
        if uses_linux_calls {
            print_system_calls(page_fault);
        }
        return;
    }
    log!(
        "[fault] {name} (vector {vector}) err={error:#x} in a ring-3 task at rip={at:#018x} (CR2={address:#018x}) \
         {Task} -- terminating it"
    );
    describe(at, page_fault);
    print_registers(registers);
    print_code(registers, address);
    if uses_linux_calls {
        print_system_calls(page_fault);
        backtrace::print(registers);
    }
    end_by_fault(registers);
}

pub fn in_kernel(registers: &Registers) -> ! {
    let vector = registers.int_no as usize;
    let (name, error) = (NAMES[vector], registers.err_code);
    interrupt::disable();
    let cpu = super::this() as i32;
    if PANICKING_CPU.compare_exchange(NO_CPU, cpu, AcqRel, Acquire).is_err() {
        halt();
    }
    console::start_panic();
    local_apic::stop_others();
    log!("\n*** KERNEL PANIC: CPU EXCEPTION ***");
    log!("  {name} (vector {vector})   error_code={error:#x}");
    if vector == NON_MASKABLE && lockup::is_on() {
        log!("  >>> LOCKUP: no tick for {} s, and interrupts are off <<<", lockup::MOST_S);
    }
    if vector == PAGE_FAULT {
        let address = faulting_address();
        log!("  faulting address (CR2) = {address:#018x}");
        if stacks::is_in_window(address) {
            log!("  >>> KERNEL STACK OVERFLOW: a task overran its kernel stack into a guard page <<<");
        }
    }
    if vector == DOUBLE_FAULT && stacks::is_in_window(registers.rsp) {
        log!("  >>> KERNEL STACK OVERFLOW: a task overran its kernel stack (its #PF escalated to a #DF) <<<");
    }
    print_registers(registers);
    symbols::print_calls(registers.rip, registers.rbp);
    if RESTARTS_AFTER_PANIC.load(Relaxed) {
        log!("  watchdog: rebooting in ~10s...");
        (0..RESTART_DELAY).for_each(|turn| {
            black_box(turn);
        });
        acpi::restart();
    }
    let refused = console::refused_turns();
    if refused != 0 {
        log!("  [con] {refused} attempt(s) to take the console lock IN PANIC MODE -- refused");
    }
    console::show_on_screen();
    log!("*** KERNEL PANIC ***");
    log!("  {name} (vector {vector}) err={error:#x} rip={:#018x}", registers.rip);
    log!("  system halted.");
    halt()
}

/// A Linux program may not make this system's own calls. Linux without 32-bit programs refuses `int 0x80` like this.
pub fn refuse_instruction(registers: &mut Registers, vector: usize) {
    const GENERAL_PROTECTION: u64 = 13;
    const IN_THE_VECTORS: u64 = 2;
    const LEN: u64 = 2;
    registers.rip = registers.rip.wrapping_sub(LEN);
    (registers.int_no, registers.err_code) = (GENERAL_PROTECTION, (vector as u64 * 8) | IN_THE_VECTORS);
    handle(registers);
}

pub fn handle(registers: &mut Registers) {
    let is_from_program = is_from_ring_3(registers);
    match registers.int_no as usize {
        BREAKPOINT if !is_from_program && gdb::is_armed() => gdb::serve(registers),
        BREAKPOINT if !is_from_program => {
            log!("[int] #BP breakpoint trap at rip={:#018x} (resuming)", registers.rip)
        }
        DEBUG if !is_from_program && gdb::is_armed() => {
            registers.rflags &= !SINGLE_STEP;
            gdb::serve(registers);
        }
        DEBUG if is_from_program => trace::step_was_taken(registers),
        // Some hypervisors do not say which watchpoint it was, and the kernel never has one of its own.
        DEBUG => {
            trace::note_hit_by_kernel();
            registers.rflags &= !SINGLE_STEP;
        }
        _ if is_from_program => {
            task::enter_kernel();
            in_program(registers);
            task::leave_kernel();
        }
        PAGE_FAULT if user::end_copy(registers) => {}
        _ => in_kernel(registers),
    }
}

pub fn restart_after_panic() {
    RESTARTS_AFTER_PANIC.store(true, Relaxed);
    log!("[ ok ] the machine restarts after a panic");
}
