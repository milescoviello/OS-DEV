use core::arch::{asm, global_asm, naked_asm};
use core::mem::offset_of;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::fault;
use super::interrupt::{self, dispatch};
use super::segments::{KERNEL_CODE, TablePointer, USER_DATA};
use crate::cpu::Registers;

const VECTORS: usize = 256;
const STUB_SIZE: usize = 16;
const INTERRUPT_GATE: u64 = 0x8E;
const RING_3_MAY_CALL: u64 = 0x60;
const DOUBLE_FAULT: usize = 8;
const DOUBLE_FAULT_STACK: u64 = 1;
const NON_MASKABLE_STACK: u64 = 2;
const DEBUG_STACK: u64 = 3;

static GATES: [[AtomicU64; 2]; VECTORS] = [const { [const { AtomicU64::new(0) }; 2] }; VECTORS];

// The CPU pushes an error code for some exceptions only; the others push a zero to keep one layout.
global_asm!(
    ".balign 16",
    "vector_stubs:",
    ".set vector, 0",
    ".rept 256",
    ".balign 16",
    ".if !(vector == 8 || (vector >= 10 && vector <= 14) || vector == 17 || vector == 21 || vector == 29 || vector == 30)",
    "pushq $0",
    ".endif",
    "pushq $vector",
    ".if vector == 1",
    "jmp {enter_from_debug}",
    ".else",
    "jmp {enter}",
    ".endif",
    ".set vector, vector + 1",
    ".endr",
    enter = sym enter,
    enter_from_debug = sym enter_from_debug,
    options(att_syntax),
);

unsafe extern "C" {
    static vector_stubs: [[u8; STUB_SIZE]; VECTORS];
}

const _: () = assert!(offset_of!(Registers, int_no) == 15 * 8 && size_of::<Registers>() == 22 * 8);

#[unsafe(naked)]
unsafe extern "C" fn enter() {
    naked_asm!(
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
        "call {dispatch}",
        "jmp {resume}",
        dispatch = sym dispatch,
        resume = sym resume,
    )
}

/// A watchpoint on the operand of `mov ss` waits for the end of the next instruction. When that is `syscall`, the kernel
/// is already running then, but still on the stack of the program (CVE-2018-8897). So this exception has a stack of its
/// own, which only one can use at a time, and a program's exception, which can wait for its debugger, moves to the stack
/// of the task.
#[unsafe(naked)]
unsafe extern "C" fn enter_from_debug() {
    naked_asm!(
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
        "test byte ptr [rsp + {CS}], 3",
        "jz 2f",
        "mov rsi, rsp",
        "swapgs",
        "mov rdi, gs:[0]",
        "swapgs",
        "sub rdi, {FRAME}",
        "mov ecx, {FRAME} / 8",
        "mov rsp, rdi",
        "rep movsq",
        "2:",
        "mov rdi, rsp",
        "call {dispatch}",
        "jmp {resume}",
        CS = const offset_of!(Registers, cs),
        FRAME = const size_of::<Registers>(),
        dispatch = sym dispatch,
        resume = sym resume,
    )
}

#[unsafe(naked)]
unsafe extern "C" fn resume() {
    naked_asm!(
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
        "iretq",
    )
}

/// # Safety
/// `registers` describe a program that may run, and the caller's stack is not needed again.
#[unsafe(naked)]
#[unsafe(no_mangle)]
unsafe extern "C" fn iret_to_user(registers: *mut Registers) -> ! {
    naked_asm!(
        "cli",
        "mov eax, {user_data}",
        "mov ds, ax",
        "mov es, ax",
        "mov rsp, rdi",
        "jmp {resume}",
        user_data = const USER_DATA,
        resume = sym resume,
    )
}

fn gate(handler: u64, kind: u64, stack: u64) -> [u64; 2] {
    let low =
        handler & 0xFFFF | u64::from(KERNEL_CODE) << 16 | stack << 32 | kind << 40 | (handler >> 16 & 0xFFFF) << 48;
    [low, handler >> 32]
}

pub fn fill() {
    for vector in interrupt::used_vectors() {
        let handler = (&raw const vector_stubs).addr() + vector * STUB_SIZE;
        let is_for_programs = matches!(vector, interrupt::SYSTEM_CALL | fault::BREAKPOINT);
        let kind = if is_for_programs { INTERRUPT_GATE | RING_3_MAY_CALL } else { INTERRUPT_GATE };
        let stack = match vector {
            DOUBLE_FAULT => DOUBLE_FAULT_STACK,
            interrupt::NON_MASKABLE => NON_MASKABLE_STACK,
            fault::DEBUG => DEBUG_STACK,
            _ => 0,
        };
        for (half, value) in GATES[vector].iter().zip(gate(handler as u64, kind, stack)) {
            half.store(value, Relaxed);
        }
    }
    load();
}

pub fn load() {
    let pointer = TablePointer::new(&GATES);
    // SAFETY: the table stays for good, and its gates lead to the stubs above.
    unsafe { asm!("lidt [{}]", in(reg) &raw const pointer, options(readonly, nostack, preserves_flags)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gate_spreads_its_handler_over_three_fields() {
        assert_eq!(gate(0xFFFF_FFFF_8123_4567, 0x8E, 1), [0x8123_8E01_0008_4567, 0xFFFF_FFFF]);
    }
}
