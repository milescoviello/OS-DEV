use core::ffi::CStr;
use core::fmt;
use core::hint::black_box;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering::*};

use capi::export;

use super::interrupt::{self, is_from_ring_3};
use super::{faulting_address, gdb, gfni, halt, time_stamp};
use crate::bindings::{self, registers};
use crate::{console, log, symbols, user};

const DEBUG: usize = 1;
const BREAKPOINT: usize = 3;
const INVALID_OPCODE: usize = 6;
const DOUBLE_FAULT: usize = 8;
const PAGE_FAULT: usize = 14;

const SINGLE_STEP: u64 = 1 << 8;
const PRESENT: u64 = 1;
const PAGE_MASK: u64 = !0xFFF;

const STACK_CANARY: u64 = 0x28;
const READ_STACK_CANARY: [u8; 6] = [0x64, 0x48, 0x8B, 0x04, 0x25, 0x28];
const MOST_REPORTS: u32 = 8;
const NO_CPU: i32 = -1;
const RESTART_DELAY: u64 = 8_000_000_000;

static REPORTS: AtomicU32 = AtomicU32::new(0);
static PANICKING_CPU: AtomicI32 = AtomicI32::new(NO_CPU);
static RESTARTS_AFTER_PANIC: AtomicBool = AtomicBool::new(false);

unsafe extern "C" {
    static g_pf_count: AtomicU64;
    static g_pf_cycles: AtomicU64;
    static g_pf_repaired: AtomicU64;
}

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

fn print_registers(r: &registers) {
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
        // SAFETY: the running task and its name stay while its fault is reported.
        let (id, name) =
            unsafe { (bindings::task_current_id(), CStr::from_ptr(bindings::task_name_of(bindings::task_self()))) };
        write!(out, "[tid {id} '{}']", name.to_bytes().escape_ascii())
    }
}

/// A read of the stack canary at `fs:0x28` faults when a thread runs without its thread-local storage.
fn print_thread_pointer() {
    let (mut live, mut cached, mut cpu) = (0, 0, -1);
    let (mut writer, mut write, mut writes) = (-1, 0, 0);
    // SAFETY: every pointer is valid for its call, and the running task stays while its fault is reported.
    let (saved, switches) = unsafe {
        bindings::task_fs_base_live(&raw mut live, &raw mut cached, &raw mut cpu);
        bindings::task_fs_base_last(&raw mut writer, &raw mut write, &raw mut writes);
        (bindings::task_fs_base(), bindings::task_nswitch_of(bindings::task_self()))
    };
    log!("[fault]   the thread pointer is saved={saved:#x} live={live:#x} cached={cached:#x} core={cpu}");
    log!(
        "[fault]   tid {writer} wrote it last (write {write} of {writes}); this thread was switched to {switches} times"
    );
}

fn print_code(registers: &registers, address: u64) {
    // SAFETY: only looks at the running program's page tables.
    let is_mapped = |at: u64| unsafe { bindings::vmm_pte_raw(at & PAGE_MASK) } & PRESENT != 0;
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

fn print_system_calls(page_fault: Option<u64>, why: &CStr) {
    // SAFETY: the trace only reads what the kernel recorded.
    unsafe {
        bindings::lx_trace_dump_fault();
        if let Some(address) = page_fault {
            bindings::lx_trace_dump_addr(why.as_ptr(), address);
        }
    }
}

fn repair_page(registers: &registers, address: u64) -> bool {
    let start = time_stamp();
    // SAFETY: the address and error code are from the running program's page fault.
    let is_repaired = unsafe { bindings::app_fault_handle(address, registers.err_code) } != 0;
    // SAFETY: C defines these counters, and `AtomicU64` has the layout of the `uint64_t` they are.
    unsafe {
        g_pf_cycles.fetch_add(time_stamp() - start, Relaxed);
        g_pf_count.fetch_add(1, Relaxed);
        g_pf_repaired.fetch_add(is_repaired.into(), Relaxed);
    }
    is_repaired
}

fn describe(address: u64, page_fault: Option<u64>) {
    // SAFETY: only looks at the running program's memory map.
    unsafe {
        bindings::app_describe_addr(address);
        if let Some(address) = page_fault {
            bindings::app_describe_fault_addr(address);
        }
    }
}

fn in_program(registers: &mut registers) {
    let vector = registers.int_no as usize;
    let page_fault = (vector == PAGE_FAULT).then(faulting_address);
    let address = page_fault.unwrap_or(0);
    if page_fault.is_some_and(|address| repair_page(registers, address))
        || vector == INVALID_OPCODE && gfni::emulate(registers)
    {
        return;
    }
    let (name, error, at) = (NAMES[vector], registers.err_code, registers.rip);
    // SAFETY: the structure is plain numbers.
    let before = unsafe { core::ptr::read(registers) };
    // SAFETY: only reads a counter.
    let uses_linux_calls = unsafe { bindings::lx_syscalls_made() } != 0;
    // SAFETY: `registers` are the running program's, and the kernel returns to them.
    let is_delivered = unsafe {
        let signal = bindings::app_fault_signal(registers, address);
        bindings::app_signal_deliver(registers, signal) != 0
    };
    if is_delivered {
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
            print_system_calls(page_fault, c"this caught fault");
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
        print_system_calls(page_fault, c"this fault");
        // SAFETY: `registers` are the running program's.
        unsafe { bindings::lx_user_backtrace(registers) };
    }
    // SAFETY: ends the program, so nothing returns to `registers`.
    unsafe { bindings::app_fault_current(registers) };
}

fn in_kernel(registers: &registers) -> ! {
    let vector = registers.int_no as usize;
    let (name, error) = (NAMES[vector], registers.err_code);
    interrupt::disable();
    let cpu = super::this() as i32;
    if PANICKING_CPU.compare_exchange(NO_CPU, cpu, AcqRel, Acquire).is_err() {
        halt();
    }
    console::start_panic();
    // SAFETY: stops the other CPUs, which must not change what the report shows.
    unsafe { bindings::smp_send_panic_nmi() };
    log!("\n*** KERNEL PANIC: CPU EXCEPTION ***");
    log!("  {name} (vector {vector})   error_code={error:#x}");
    // SAFETY: only compares the address with the kernel's stacks.
    let is_guard = |address| unsafe { bindings::kstack_is_guard(address) } != 0;
    if vector == PAGE_FAULT {
        let address = faulting_address();
        log!("  faulting address (CR2) = {address:#018x}");
        if is_guard(address) {
            log!("  >>> KERNEL STACK OVERFLOW: a task overran its kernel stack into a guard page <<<");
        }
    }
    if vector == DOUBLE_FAULT && is_guard(registers.rsp) {
        log!("  >>> KERNEL STACK OVERFLOW: a task overran its kernel stack (its #PF escalated to a #DF) <<<");
    }
    print_registers(registers);
    symbols::print_calls(registers.rip, registers.rbp);
    if RESTARTS_AFTER_PANIC.load(Relaxed) {
        log!("  watchdog: rebooting in ~10s...");
        (0..RESTART_DELAY).for_each(|turn| {
            black_box(turn);
        });
        // SAFETY: nothing is left to save.
        unsafe { bindings::acpi_reboot() };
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

pub fn handle(registers: &mut registers) {
    let is_from_program = is_from_ring_3(registers);
    match registers.int_no as usize {
        BREAKPOINT if gdb::is_armed() => gdb::serve(registers),
        BREAKPOINT => log!("[int] #BP breakpoint trap at rip={:#018x} (resuming)", registers.rip),
        DEBUG if !is_from_program && gdb::is_armed() => {
            registers.rflags &= !SINGLE_STEP;
            gdb::serve(registers);
        }
        // SAFETY: `registers` are the running program's.
        DEBUG if is_from_program => unsafe { bindings::app_singlestep_trap(registers) },
        _ if is_from_program => in_program(registers),
        _ => in_kernel(registers),
    }
}

export! {
    fn watchdog_enable(_seconds: u32) {
        RESTARTS_AFTER_PANIC.store(true, Relaxed);
        log!("[ ok ] panic-auto-reboot armed — a crash self-heals via PXE (no HW watchdog).");
    }
}
