use core::arch::naked_asm;

use super::segments::{USER_CODE, USER_DATA};

const INTERRUPTS_ON: u64 = 1 << 9;

/// # Safety
/// `entry` and `stack` belong to a program that may run, and the caller's stack is not needed again.
#[unsafe(naked)]
#[unsafe(no_mangle)]
unsafe extern "C" fn enter_user(entry: u64, stack: u64) -> ! {
    naked_asm!(
        "mov eax, {data}",
        "mov ds, ax",
        "mov es, ax",
        "pushfq",
        "pop rax",
        "or rax, {interrupts_on}",
        "push {data}",
        "push rsi",
        "push rax",
        "push {code}",
        "push rdi",
        "xor eax, eax",
        "xor ebx, ebx",
        "xor ecx, ecx",
        "xor edx, edx",
        "xor esi, esi",
        "xor edi, edi",
        "xor ebp, ebp",
        "xor r8d, r8d",
        "xor r9d, r9d",
        "xor r10d, r10d",
        "xor r11d, r11d",
        "xor r12d, r12d",
        "xor r13d, r13d",
        "xor r14d, r14d",
        "xor r15d, r15d",
        "iretq",
        data = const USER_DATA,
        code = const USER_CODE,
        interrupts_on = const INTERRUPTS_ON,
    )
}
