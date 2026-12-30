use crate::linux_calls;
use core::arch::asm;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use super::{MOST_CPUS, this};

pub const KERNEL_CODE: u16 = 0x08;
pub const KERNEL_DATA: u16 = 0x10;
/// The numbers of Linux, which debuggers know. `sysret` wants the code right behind the data.
pub const USER_DATA: u16 = 0x28 | 3;
pub const USER_CODE: u16 = 0x30 | 3;
pub const BEFORE_USER_SEGMENTS: u16 = USER_DATA - 8;
const FIRST_TASK_STATE: u16 = 0x38;

const SEGMENTS: usize = 7;
const SLOTS: usize = SEGMENTS + 2 * MOST_CPUS;

const TASK_STATE_WORDS: usize = 26;
const RING_0_STACK: usize = 1;
const DOUBLE_FAULT_STACK: usize = 9;
const NON_MASKABLE_STACK: usize = 11;
const DEBUG_STACK: usize = 13;
const IO_MAP: usize = 25;

type TaskState = [AtomicU32; TASK_STATE_WORDS];

/// The CPU itself writes here: loading a task state marks its descriptor busy.
static DESCRIPTORS: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
static TASK_STATES: [TaskState; MOST_CPUS] = [const { [const { AtomicU32::new(0) }; TASK_STATE_WORDS] }; MOST_CPUS];

#[repr(align(16))]
struct Stack<const SIZE: usize>(UnsafeCell<[u8; SIZE]>);

// SAFETY: only the CPU that owns a stack uses it, through its stack pointer.
unsafe impl<const SIZE: usize> Sync for Stack<SIZE> {}

impl<const SIZE: usize> Stack<SIZE> {
    const fn new() -> Self {
        Self(UnsafeCell::new([0; SIZE]))
    }

    fn top(&self) -> u64 {
        (self.0.get().addr() + SIZE) as u64
    }
}

static STACKS: [Stack<16384>; MOST_CPUS] = [const { Stack::new() }; MOST_CPUS];
/// A kernel stack overflow faults again when the CPU pushes the first fault, so that one needs a stack of its own.
static DOUBLE_FAULT_STACKS: [Stack<8192>; MOST_CPUS] = [const { Stack::new() }; MOST_CPUS];
/// The interrupt also comes between the start of a system call and its change of the stack.
static NON_MASKABLE_STACKS: [Stack<8192>; MOST_CPUS] = [const { Stack::new() }; MOST_CPUS];
static DEBUG_STACKS: [Stack<8192>; MOST_CPUS] = [const { Stack::new() }; MOST_CPUS];

fn set_address(state: &TaskState, word: usize, address: u64) {
    state[word].store(address as u32, Relaxed);
    state[word + 1].store((address >> 32) as u32, Relaxed);
}

const fn descriptor(base: u32, limit: u32, access: u8, flags: u8) -> u64 {
    let (base, limit) = (base as u64, limit as u64);
    limit & 0xFFFF
        | (base & 0xFF_FFFF) << 16
        | (access as u64) << 40
        | (limit >> 16 & 0xF) << 48
        | (flags as u64) << 52
        | (base >> 24) << 56
}

fn fill() {
    let segments = [
        0,
        descriptor(0, 0xFFFFF, 0x9A, 0xA),
        descriptor(0, 0xFFFFF, 0x92, 0xC),
        0,
        0,
        descriptor(0, 0xFFFFF, 0xF2, 0xC),
        descriptor(0, 0xFFFFF, 0xFA, 0xA),
    ];
    for (slot, segment) in DESCRIPTORS.iter().zip(segments) {
        slot.store(segment, Relaxed);
    }
    for (cpu, state) in TASK_STATES.iter().enumerate() {
        set_address(state, RING_0_STACK, STACKS[cpu].top());
        set_address(state, DOUBLE_FAULT_STACK, DOUBLE_FAULT_STACKS[cpu].top());
        set_address(state, NON_MASKABLE_STACK, NON_MASKABLE_STACKS[cpu].top());
        set_address(state, DEBUG_STACK, DEBUG_STACKS[cpu].top());
        let size = size_of::<TaskState>() as u32;
        state[IO_MAP].store(size << 16, Relaxed);
        let base = (&raw const *state).addr() as u64;
        DESCRIPTORS[SEGMENTS + 2 * cpu].store(descriptor(base as u32, size - 1, 0x89, 0), Relaxed);
        DESCRIPTORS[SEGMENTS + 2 * cpu + 1].store(base >> 32, Relaxed);
    }
}

#[repr(C, packed)]
pub struct TablePointer {
    limit: u16,
    base: u64,
}

impl TablePointer {
    pub fn new<T>(table: &'static T) -> Self {
        Self { limit: (size_of::<T>() - 1) as u16, base: (&raw const *table).addr() as u64 }
    }
}

fn load(task_state: u16) {
    let pointer = TablePointer::new(&DESCRIPTORS);
    // SAFETY: the table is filled in and stays for good, and the selectors name its entries.
    unsafe {
        asm!(
            "lgdt [{pointer}]",
            "push {code}",
            "lea {next}, [rip + 2f]",
            "push {next}",
            "retfq",
            "2:",
            "mov ds, {data:x}",
            "mov es, {data:x}",
            "mov fs, {data:x}",
            "mov gs, {data:x}",
            "mov ss, {data:x}",
            "ltr {task_state:x}",
            pointer = in(reg) &raw const pointer,
            code = const KERNEL_CODE,
            next = out(reg) _,
            data = in(reg) KERNEL_DATA,
            task_state = in(reg) task_state,
        );
    }
}

pub fn load_for(cpu: usize) {
    load(FIRST_TASK_STATE + 16 * cpu as u16);
}

fn cpu_with_task_state(selector: u16) -> Option<usize> {
    let cpu = usize::from(selector.checked_sub(FIRST_TASK_STATE)?) / 16;
    (cpu < MOST_CPUS).then_some(cpu)
}

/// Each CPU loads a task state of its own, so the register that names it tells the CPUs apart. Asking the interrupt
/// controller takes 70 ns.
pub fn loaded_cpu() -> Option<usize> {
    let selector: u16;
    // SAFETY: only reads the register.
    unsafe { asm!("str {:x}", out(reg) selector, options(nomem, nostack, preserves_flags)) };
    cpu_with_task_state(selector)
}

#[cfg(test)]
pub fn set_kernel_stack(_: u64) {}

#[cfg(not(test))]
pub fn set_kernel_stack(stack: u64) {
    let cpu = this();
    set_address(&TASK_STATES[cpu], RING_0_STACK, stack);
    linux_calls::use_stack(stack);
}

pub fn start() {
    fill();
    load(FIRST_TASK_STATE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptors_spread_base_and_limit_over_their_fields() {
        assert_eq!(descriptor(0, 0xFFFFF, 0x9A, 0xA), 0x00AF_9A00_0000_FFFF);
        assert_eq!(descriptor(0x1234_5678, 0x67, 0x89, 0), 0x1200_8934_5678_0067);
    }

    #[test]
    fn a_task_state_names_its_cpu() {
        assert_eq!(cpu_with_task_state(0), None, "a CPU that has loaded none");
        assert_eq!(cpu_with_task_state(FIRST_TASK_STATE), Some(0));
        assert_eq!(cpu_with_task_state(FIRST_TASK_STATE + 16 * 15), Some(15));
        assert_eq!(cpu_with_task_state(FIRST_TASK_STATE + 16 * 16), None);
    }
}
