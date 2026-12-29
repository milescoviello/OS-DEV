use core::arch::global_asm;
use core::sync::atomic::{AtomicU64, Ordering::*};

use super::{COUNT, MOST_CPUS, count, enable_interrupts, fpu, local_apic, segments, time_stamp, vectors};
use crate::linux_calls;
use crate::memory::{flush, stacks, tables, window};
use crate::{acpi, log, parallel, serial, task, timer};

const CODE_PAGE: u32 = 8;
const CODE: u64 = CODE_PAGE as u64 * 4096;
const PARAMETERS: u64 = 0x7000;
const STACK_SIZE: u64 = 256 * 1024;

pub static IDLE_CYCLES: AtomicU64 = AtomicU64::new(0);

#[repr(C)]
struct Parameters {
    root: u64,
    stack: u64,
    entry: u64,
}

// A CPU starts in 16-bit mode at a page below 1 MiB, so this code is copied there. Its jumps and pointers name
// addresses in the copy.
global_asm!(
    ".pushsection .rodata",
    ".balign 16",
    ".set copy, {code}",
    ".set parameters, {parameters}",
    "cpu_start:",
    ".code16",
    "ljmp $0, $(copy + 1f - cpu_start)",
    "1:",
    "cli",
    "cld",
    "xorw %ax, %ax",
    "movw %ax, %ds",
    "movw %ax, %es",
    "movw %ax, %ss",
    "lgdtl copy + 7f - cpu_start",
    "movl %cr0, %eax",
    "orl $1, %eax",
    "movl %eax, %cr0",
    "ljmp $0x08, $(copy + 2f - cpu_start)",
    ".code32",
    "2:",
    "movw $0x10, %ax",
    "movw %ax, %ds",
    "movw %ax, %es",
    "movw %ax, %ss",
    "movw %ax, %fs",
    "movw %ax, %gs",
    "movl %cr4, %eax",
    "orl $(1 << 5), %eax",
    "movl %eax, %cr4",
    "movl parameters, %eax",
    "movl %eax, %cr3",
    "movl $0x80000001, %eax",
    "cpuid",
    "andl $(1 << 20), %edx",
    "movl %edx, %ebx",
    "movl $0xC0000080, %ecx",
    "rdmsr",
    "orl $(1 << 8), %eax",
    "testl %ebx, %ebx",
    "jz 3f",
    "orl $(1 << 11), %eax",
    "3:",
    "wrmsr",
    "movl %cr0, %eax",
    "orl $(1 << 31), %eax",
    "movl %eax, %cr0",
    "ljmp $0x18, $(copy + 4f - cpu_start)",
    ".code64",
    "4:",
    "movw $0x10, %ax",
    "movw %ax, %ds",
    "movw %ax, %es",
    "movw %ax, %ss",
    "movw %ax, %fs",
    "movw %ax, %gs",
    "movl $(parameters + 8), %edi",
    "movq (%rdi), %rsp",
    "movl $(parameters + 16), %edi",
    "movq (%rdi), %rax",
    "callq *%rax",
    "5:",
    "cli",
    "hlt",
    "jmp 5b",
    ".balign 8",
    "6:",
    ".quad 0",
    ".quad 0x00CF9A000000FFFF",
    ".quad 0x00CF92000000FFFF",
    ".quad 0x0020980000000000",
    "7:",
    ".word 7b - 6b - 1",
    ".long copy + 6b - cpu_start",
    "cpu_start_end:",
    ".popsection",
    code = const CODE,
    parameters = const PARAMETERS,
    options(att_syntax),
);

unsafe extern "C" {
    static cpu_start: u8;
    static cpu_start_end: u8;
}

pub fn sleep_until_interrupt() {
    let start = time_stamp();
    task::account::sleep_until_interrupt();
    IDLE_CYCLES.fetch_add(time_stamp() - start, Relaxed);
}

pub fn idle() {
    let changes = task::changes();
    task::give_way();
    if !serial::fill_port() {
        rest_unless(|| task::changes() != changes);
    }
}

/// Work that arrives between the last look and the sleep would wait for the next tick, so interrupts are off here.
fn rest_unless(has_work: impl FnOnce() -> bool) {
    super::interrupt::disable();
    local_apic::set_idle(true);
    if has_work() {
        enable_interrupts();
    } else {
        sleep_until_interrupt();
        local_apic::is_awake();
    }
    local_apic::set_idle(false);
}

unsafe extern "C" fn run() -> ! {
    // They start one after the other, so this one is the next.
    segments::load_for(count());
    local_apic::turn_on();
    vectors::load();
    fpu::turn_on();
    linux_calls::set_up_this_cpu();
    super::turn_on_guards();
    super::allow_combined_writes();
    task::use_whole_float_state();
    local_apic::start_timer();
    COUNT.fetch_add(1, SeqCst);
    task::adopt_this_cpu(tables::root());
    enable_interrupts();
    work()
}

pub fn work() -> ! {
    loop {
        let changes = task::changes();
        parallel::help();
        if task::give_way_to_all() {
            continue;
        }
        rest_unless(|| parallel::has_work() || task::changes() != changes);
    }
}

pub fn start_others() {
    local_apic::find();
    let this = local_apic::id();
    let mut ids = [0; MOST_CPUS];
    let mut found = 0;
    for (slot, id) in ids.iter_mut().zip(acpi::cpus()) {
        *slot = id;
        found += 1;
    }
    local_apic::calibrate_timer();
    local_apic::start_timer_without_ticks();
    if found <= 1 {
        return log!("[smp] uniprocessor (MADT lists {} CPU{})", found.max(1), if found == 1 { "" } else { "s" });
    }

    let (start, end) = (&raw const cpu_start, &raw const cpu_start_end);
    let parameters = window::<Parameters>(PARAMETERS);
    // SAFETY: both pages are below 1 MiB, which the kernel keeps for itself and uses for nothing else.
    unsafe { window::<u8>(CODE).copy_from_nonoverlapping(start, end.addr() - start.addr()) };
    for &id in ids[..found].iter().filter(|&&id| usize::from(id) != this) {
        let Some(stack) = stacks::new(STACK_SIZE) else {
            log!("[smp] no stack for apic={id}");
            continue;
        };
        let entry = run as unsafe extern "C" fn() -> !;
        // SAFETY: as above, and the CPU that read the last ones is running.
        unsafe {
            parameters.write_volatile(Parameters {
                root: tables::root(),
                stack: stack + STACK_SIZE,
                entry: entry as usize as u64,
            });
        }
        let before = count();
        if !local_apic::start_cpu(id, CODE_PAGE, || count() > before) {
            // It can still come, and would find the stack of the next one then.
            log!("[smp] AP apic={id} did not come up, so no more of them are started");
            break;
        }
    }
    log!("[smp] {} of {found} CPUs online (BSP apic={this})", count());
    parallel::test();
}

pub fn test_flush() {
    if count() <= 1 {
        return log!("[ ok ] TLB shootdown: 1 core, nothing to shoot down");
    }
    let (before, start) = (flush::count(), timer::ms());
    flush::others_forget();
    log!(
        "[ ok ] TLB shootdown IPI: {} core(s) acked in {}ms (count {before} -> {})",
        count() - 1,
        timer::ms() - start,
        flush::count()
    );
}
