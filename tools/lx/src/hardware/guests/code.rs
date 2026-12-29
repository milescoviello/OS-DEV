use std::arch::global_asm;

pub const CODE: u64 = 0x1000;
pub const TEXT: u64 = 0x2000;
pub const TAKEN: u64 = 0x2100;
pub const NUMBERS: u64 = 0x3000;
pub const COPIES: u64 = 0x3100;
pub const COUNTS: u64 = 0x4000;
pub const STACK: u64 = 0x8000;
pub const SECOND: u64 = 0x9000;
pub const DEVICE: u64 = 0x1000_0000;
pub const NOWHERE: u64 = 0x4000_0000;

macro_rules! guest_code {
    ($($name:ident $end:ident $width:literal: $($line:literal)*;)*) => {
        $(global_asm!(
            ".pushsection .rodata",
            ".balign 64",
            concat!(".globl ", stringify!($name)),
            concat!(stringify!($name), ":"),
            $width,
            $($line,)*
            ".code64",
            concat!(".globl ", stringify!($end)),
            concat!(stringify!($end), ":"),
            ".popsection",
        );)*
        #[allow(non_upper_case_globals)]
        pub mod blobs {
            unsafe extern "C" {
                $(pub static $name: u8; pub static $end: u8;)*
            }
        }
    };
}

pub fn bytes(start: *const u8, end: *const u8) -> &'static [u8] {
    // SAFETY: both are labels around one block of read-only data.
    unsafe { std::slice::from_raw_parts(start, end.addr() - start.addr()) }
}

macro_rules! blob {
    ($start:ident $end:ident) => {
        $crate::hardware::guests::code::bytes(
            &raw const $crate::hardware::guests::code::blobs::$start,
            &raw const $crate::hardware::guests::code::blobs::$end,
        )
    };
}
pub(super) use blob;

guest_code! {
    guest_ports guest_ports_end ".code16":
        "mov dx, 0x3F8"
        "in al, dx"
        "inc al"
        "out dx, al"
        "mov eax, 0x89ABCDEF"
        "out dx, eax"
        "cld"
        "mov si, 0x2000"
        "mov cx, 5"
        "rep outsb"
        "mov di, 0x2100"
        "mov cx, 4"
        "rep insw"
        "mov bx, 0xA000"
        "mov es, bx"
        "mov word ptr es:[0x10], 0x1234"
        "mov al, es:[0x20]"
        "out dx, al"
        "hlt"
        "mov al, 7"
        "out dx, al"
        "hlt";
    guest_devices guest_devices_end ".code64":
        "mov ebx, 0x10000000"
        "mov dword ptr [rbx], 0x11223344"
        "mov eax, [rbx + 8]"
        "add qword ptr [rbx + 16], 5"
        "movzx ecx, byte ptr [rbx + 3]"
        "movsx r9, word ptr [rbx + 6]"
        "mov r8d, 2"
        "lock xadd [rbx + 24], r8d"
        "mov esi, 0x3000"
        "lea rdi, [rbx + 0x100]"
        "mov ecx, 3"
        "rep movsq"
        "lea rsi, [rbx + 0x200]"
        "mov edi, 0x3100"
        "mov ecx, 2"
        "rep movsd"
        "test dword ptr [rbx + 40], 0x80"
        "setnz r10b"
        "hlt";
    guest_state guest_state_end ".code64":
        "mov ecx, 0xC0000082"
        "mov eax, 0x1234"
        "mov edx, 0xFFFFFFFF"
        "wrmsr"
        "xor eax, eax"
        "xor edx, edx"
        "rdmsr"
        "shl rdx, 32"
        "or rax, rdx"
        "mov r8, rax"
        "mov eax, 0x40000000"
        "cpuid"
        "mov r9d, ebx"
        "mov rax, cr4"
        "or eax, 0x600"
        "mov cr4, rax"
        "mov r10, cr4"
        "movups xmm3, [0x3000]"
        "paddd xmm3, xmm3"
        "movups [0x3100], xmm3"
        "rdtsc"
        "shl rdx, 32"
        "lea r11, [rdx + rax]"
        "mov rax, cr3"
        "mov cr3, rax"
        "mov eax, 0x5555"
        "mov dr1, rax"
        "mov r12, dr1"
        "mov r13, cr8"
        "hlt";
    guest_faults guest_faults_end ".code64":
        "ud2"
        "mov rax, qword ptr ds:[0x40000008]"
        "mov ecx, 0x12345"
        "rdmsr"
        "sti"
        "2:"
        "pause"
        "cmp qword ptr [0x4200], 3"
        "jb 2b"
        "cli"
        "hlt"
        ".balign 64"
        "add qword ptr [0x4030], 1"
        "add qword ptr [rsp], 2"
        "iretq"
        ".balign 64"
        "mov rax, cr2"
        "mov [0x4800], rax"
        "pop qword ptr [0x4808]"
        "add qword ptr [0x4070], 1"
        "add qword ptr [rsp], 8"
        "iretq"
        ".balign 64"
        "pop qword ptr [0x4810]"
        "add qword ptr [0x4068], 1"
        "add qword ptr [rsp], 2"
        "iretq"
        ".balign 64"
        "add qword ptr [0x4200], 1"
        "iretq";
    guest_count guest_count_end ".code64":
        "mov ecx, 200000"
        "2:"
        "lock inc qword ptr [0x4000]"
        "loop 2b"
        "hlt";
    guest_ports_fast guest_ports_fast_end ".code64":
        "mov ecx, 20000"
        "mov edx, 0x3F8"
        "2:"
        "out dx, al"
        "dec ecx"
        "jnz 2b"
        "hlt";
    guest_cpuid_fast guest_cpuid_fast_end ".code64":
        "mov esi, 20000"
        "2:"
        "xor eax, eax"
        "cpuid"
        "dec esi"
        "jnz 2b"
        "hlt";
    guest_storm guest_storm_end ".code64":
        "mov ebx, 0x10000000"
        "mov edx, 0x3F8"
        "mov esi, 0x100000"
        "sti"
        "2:"
        "mov [rbx], eax"
        "add r8d, [rbx + 4]"
        "out dx, al"
        "in al, dx"
        "lock inc qword ptr [rsi]"
        "add esi, 4096"
        "cmp esi, 0x1F0000"
        "jb 3f"
        "mov esi, 0x100000"
        "3:"
        "xor eax, eax"
        "cpuid"
        "mov ebx, 0x10000000"
        "mov edx, 0x3F8"
        "cmp qword ptr [0x4200], 60"
        "jb 2b"
        "cli"
        "hlt"
        ".balign 64"
        "lock add qword ptr [0x4200], 1"
        "iretq";
    guest_second guest_second_end ".code16":
        "xor ax, ax"
        "mov ds, ax"
        "mov dword ptr [0x4100], 0x55"
        "cli"
        "2:"
        "hlt"
        "jmp 2b";
    guest_chips guest_chips_end ".code64":
        "mov ebx, 0xFEE00000"
        "mov ecx, 0xFEC00000"
        "mov dx, 0x3F8"
        "mov al, 0xFF"
        "out 0x21, al"
        "mov dword ptr [rbx + 0xF0], 0x1FF"
        "mov dword ptr [rbx + 0x310], 0x1000000"
        "mov dword ptr [rbx + 0x300], 0x4500"
        "mov dword ptr [rbx + 0x300], 0x4609"
        "2:"
        "pause"
        "cmp dword ptr [0x4100], 0x55"
        "jne 2b"
        "mov dword ptr [rbx + 0x3E0], 0xB"
        "mov dword ptr [rbx + 0x320], 0x20040"
        "mov dword ptr [rbx + 0x380], 20000000"
        "sti"
        "3:"
        "hlt"
        "cmp qword ptr [0x4200], 5"
        "jb 3b"
        "mov dword ptr [rbx + 0x380], 0"
        "mov dword ptr [rcx], 0x1B"
        "mov dword ptr [rcx + 0x10], 0"
        "mov dword ptr [rcx], 0x1A"
        "mov dword ptr [rcx + 0x10], 0x41"
        "mov al, 1"
        "cli"
        "out dx, al"
        "4:"
        "sti"
        "hlt"
        "cli"
        "cmp qword ptr [0x4208], 1"
        "jb 4b"
        "mov al, 0x11"
        "out 0x20, al"
        "mov al, 0x50"
        "out 0x21, al"
        "mov al, 4"
        "out 0x21, al"
        "mov al, 1"
        "out 0x21, al"
        "mov al, 0xBF"
        "out 0x21, al"
        "mov dword ptr [rbx + 0x350], 0x700"
        "mov al, 2"
        "out dx, al"
        "5:"
        "sti"
        "hlt"
        "cli"
        "cmp qword ptr [0x42B0], 1"
        "jb 5b"
        "mov eax, [rbx + 0x20]"
        "mov al, 3"
        "out dx, eax"
        "cli"
        "hlt"
        ".balign 64"
        "lock add qword ptr [0x4200], 1"
        "push rbx"
        "mov ebx, 0xFEE00000"
        "mov dword ptr [rbx + 0xB0], 0"
        "pop rbx"
        "iretq"
        ".balign 64"
        "lock add qword ptr [0x4208], 1"
        "push rbx"
        "mov ebx, 0xFEE00000"
        "mov dword ptr [rbx + 0xB0], 0"
        "pop rbx"
        "iretq"
        ".balign 64"
        "lock add qword ptr [0x42B0], 1"
        "iretq";
    guest_forever guest_forever_end ".code64":
        "2:"
        "inc qword ptr [0x4000]"
        "jmp 2b";
    guest_exchange guest_exchange_end ".code64":
        "mov edx, 0x3F8"
        "2:"
        "mov rax, [0x3000]"
        "out dx, eax"
        "inc rax"
        "mov [0x3100], rax"
        "out dx, eax"
        "jmp 2b";
}
