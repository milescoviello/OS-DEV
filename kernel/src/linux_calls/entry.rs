use core::arch::naked_asm;
use core::cell::UnsafeCell;

use crate::cpu::segments::{BEFORE_USER_SEGMENTS, KERNEL_CODE, USER_CODE, USER_DATA};
use crate::cpu::{self, MOST_CPUS, read_register, write_register};

const FEATURES: u32 = 0xC000_0080;
const SELECTORS: u32 = 0xC000_0081;
const ENTRY: u32 = 0xC000_0082;
const CLEARED_FLAGS: u32 = 0xC000_0084;
const WAITING_GS_START: u32 = 0xC000_0102;

const HAS_SYSTEM_CALLS: u64 = 1;

const TRAP: u64 = 0x100;
const INTERRUPTS: u64 = 0x200;
const DIRECTION: u64 = 0x400;
const NESTED_TASK: u64 = 0x4000;
const RESUME: u64 = 0x1_0000;
const ALIGNMENT_CHECK: u64 = 0x4_0000;

/// The entry reads both through GS.
#[repr(C, align(64))]
struct Stacks {
    kernel: UnsafeCell<u64>,
    program: UnsafeCell<u64>,
}

// SAFETY: each CPU only uses its own, and only with interrupts off.
unsafe impl Sync for Stacks {}

static STACKS: [Stacks; MOST_CPUS] =
    [const { Stacks { kernel: UnsafeCell::new(0), program: UnsafeCell::new(0) } }; MOST_CPUS];

fn own_stacks() -> &'static Stacks {
    &STACKS[cpu::this()]
}

/// GS belongs to the program. The place of this CPU's stacks waits next to it, and the entry exchanges the two only until
/// it has changed the stack: another task can run before the system call is over.
fn point_gs_at(stacks: &'static Stacks) {
    let address = core::ptr::from_ref(stacks).expose_provenance() as u64;
    // SAFETY: only the entry uses this register.
    unsafe {
        if read_register(WAITING_GS_START) != address {
            write_register(WAITING_GS_START, address);
        }
    }
}

pub fn use_stack(end: u64) {
    let stacks = own_stacks();
    // SAFETY: only this CPU uses it, and system calls of this CPU read it later.
    unsafe { stacks.kernel.get().write(end) };
    point_gs_at(stacks);
}

pub fn set_up_this_cpu() {
    point_gs_at(own_stacks());
    let entry = enter as *const () as u64;
    // SAFETY: the entry keeps to what the `syscall` instruction asks for.
    unsafe {
        write_register(SELECTORS, u64::from(KERNEL_CODE) << 32 | u64::from(BEFORE_USER_SEGMENTS) << 48);
        write_register(ENTRY, entry);
        write_register(CLEARED_FLAGS, TRAP | INTERRUPTS | DIRECTION | NESTED_TASK | ALIGNMENT_CHECK);
        write_register(FEATURES, read_register(FEATURES) | HAS_SYSTEM_CALLS);
    }
}

/// `syscall` leaves the program's stack in use, its next instruction in rcx and its flags in r11. The frame is the same
/// as that of an interrupt. `sysret` is much faster than `iretq`, but it takes the address and the flags from the same two
/// registers, and faults in the kernel for an address that no program can have. After a signal or a debugger changed them,
/// and to step through a program, the way back is `iretq`.
///
/// # Safety
/// Only the `syscall` instruction comes here.
#[unsafe(naked)]
unsafe extern "C" fn enter() {
    naked_asm!(
        "swapgs",
        "mov gs:[8], rsp",
        "mov rsp, gs:[0]",
        "push {USER_DATA}",
        "push qword ptr gs:[8]",
        "swapgs",
        "push r11",
        "push {USER_CODE}",
        "push rcx",
        "push 0",
        "push 0x80",
        "push rax",
        "push rbx",
        "push rcx",
        "push rdx",
        "push rsi",
        "push rdi",
        "push rbp",
        "push r8",
        "push r9",
        "push r10",
        "push r11",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "cld",
        "mov rdi, rsp",
        "call {handle}",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop r11",
        "pop r10",
        "pop r9",
        "pop r8",
        "pop rbp",
        "pop rdi",
        "pop rsi",
        "pop rdx",
        "pop rcx",
        "pop rbx",
        "pop rax",
        "add rsp, 16",
        "cmp rcx, [rsp]",
        "jne 2f",
        "cmp r11, [rsp + 16]",
        "jne 2f",
        "cmp dword ptr [rsp + 4], {HIGHEST_HALF}",
        "ja 2f",
        "test r11d, {STEPS}",
        "jnz 2f",
        "mov rsp, [rsp + 24]",
        "sysretq",
        "2:",
        "iretq",
        handle = sym super::handle,
        USER_DATA = const USER_DATA,
        USER_CODE = const USER_CODE,
        HIGHEST_HALF = const 0x7FFF,
        STEPS = const TRAP | RESUME,
    )
}
