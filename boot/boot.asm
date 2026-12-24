default abs

MB_MAGIC    equ 0x1BADB002
MB_FLAGS    equ (1 << 0) | (1 << 1) | (1 << 2)
MB_CHECKSUM equ -(MB_MAGIC + MB_FLAGS)

section .multiboot
align 4
    dd MB_MAGIC
    dd MB_FLAGS
    dd MB_CHECKSUM
    dd 0, 0, 0, 0, 0
    dd 0
    dd 2560
    dd 1440
    dd 32

; GRUB hands over a framebuffer only through this header's tag; QEMU's loader reads only the first header.
align 8
mb2_start:
    dd 0xE85250D6
    dd 0
    dd mb2_end - mb2_start
    dd -(0xE85250D6 + 0 + (mb2_end - mb2_start))
    align 8
    dw 5
    dw 0
    dd 20
    dd 2560
    dd 1440
    dd 32
    align 8
    dw 0
    dw 0
    dd 8
mb2_end:

; The kernel is linked at KVMA + 1 MiB and loaded at 1 MiB. Until paging is on, a symbol's address needs V2P.
%define KVMA 0xFFFFFFFF80000000
%define V2P(x) ((x) - KVMA)

section .text
bits 32
global _start
_start:
    mov esp, V2P(stack_top)

    mov [V2P(multiboot_info_ptr)], ebx
    mov [V2P(multiboot_magic)], eax

    call check_multiboot
    call check_cpuid
    call check_long_mode

    call setup_page_tables
    call enable_paging

    lgdt [V2P(gdt64.pointer_low)]
    jmp gdt64.code:V2P(long_mode_start)

    hlt

check_multiboot:
    cmp eax, 0x2BADB002
    je .ok
    cmp eax, 0x36d76289
    je .ok
    jmp .no_multiboot
.ok:
    ret
.no_multiboot:
    mov al, "0"
    jmp error

check_cpuid:
    pushfd
    pop eax
    mov ecx, eax
    xor eax, 1 << 21
    push eax
    popfd
    pushfd
    pop eax
    push ecx
    popfd
    cmp eax, ecx
    je .no_cpuid
    ret
.no_cpuid:
    mov al, "1"
    jmp error

check_long_mode:
    mov eax, 0x80000000
    cpuid
    cmp eax, 0x80000001
    jb .no_long_mode
    mov eax, 0x80000001
    cpuid
    test edx, 1 << 29
    jz .no_long_mode
    ret
.no_long_mode:
    mov al, "2"
    jmp error

; Only the first GiB: mapping all 4 GiB as cached memory covers the interrupt controllers at 0xFEC00000, whose
; acknowledgements then never arrive.
setup_page_tables:
    mov eax, V2P(pdpt_table)
    or eax, 0b11
    mov [V2P(pml4_table)], eax
    mov dword [V2P(pml4_table) + 4], 0

    mov eax, V2P(pd_table)
    or eax, 0b11
    mov [V2P(pdpt_table)], eax
    mov dword [V2P(pdpt_table) + 4], 0

    xor ecx, ecx
.map_pd:
    mov eax, ecx
    shl eax, 21
    or eax, 0b10000011
    mov [V2P(pd_table) + ecx*8], eax
    mov dword [V2P(pd_table) + ecx*8 + 4], 0
    inc ecx
    cmp ecx, 512
    jne .map_pd

    mov eax, V2P(pdpt_high)
    or eax, 0b11
    mov [V2P(pml4_table) + 511*8], eax
    mov dword [V2P(pml4_table) + 511*8 + 4], 0

    mov eax, V2P(pd_table)
    or eax, 0b11
    mov [V2P(pdpt_high) + 510*8], eax
    mov dword [V2P(pdpt_high) + 510*8 + 4], 0
    ret

enable_paging:
    mov eax, V2P(pml4_table)
    mov cr3, eax

    mov eax, cr4
    or eax, 1 << 5
    mov cr4, eax

    mov eax, 0x80000001
    cpuid
    ; Setting the no-execute bit in EFER faults on a CPU without it.
    and edx, 1 << 20
    mov ebx, edx

    mov ecx, 0xC0000080
    rdmsr
    or eax, 1 << 8
    test ebx, ebx
    jz .skip_nxe
    or eax, 1 << 11
.skip_nxe:
    wrmsr

    mov eax, cr0
    or eax, 1 << 31
    mov cr0, eax
    ret

error:
    mov dword [0xb8000], 0x4f524f45
    mov dword [0xb8004], 0x4f3a4f52
    mov dword [0xb8008], 0x4f204f20
    mov byte  [0xb800a], al
.hang:
    hlt
    jmp .hang

bits 64
long_mode_start:
    mov rax, higher_half_entry
    jmp rax

higher_half_entry:
    lgdt [gdt64.pointer]

    mov ax, gdt64.data
    mov ss, ax
    mov ds, ax
    mov es, ax
    mov fs, ax
    mov gs, ax

    mov rsp, stack_top

    mov edi, [multiboot_info_ptr]
    mov esi, [multiboot_magic]

    extern kmain
    call kmain

.hang:
    cli
    hlt
    jmp .hang

section .rodata
gdt64:
    dq 0
.code: equ $ - gdt64
    dq (1<<43) | (1<<44) | (1<<47) | (1<<53)
.data: equ $ - gdt64
    dq (1<<41) | (1<<44) | (1<<47)
.end:
.pointer:
    dw gdt64.end - gdt64 - 1
    dq gdt64
.pointer_low:
    dw gdt64.end - gdt64 - 1
    dq V2P(gdt64)

section .bss
alignb 4096
pml4_table: resb 4096
pdpt_table: resb 4096
pdpt_high:  resb 4096
pd_table:   resb 4096

global multiboot_info_ptr
multiboot_info_ptr: resq 1
multiboot_magic:    resq 1

alignb 4096
global stack_guard, stack_bottom, stack_top
stack_guard:  resb 4096
stack_bottom: resb 262144
stack_top:

section .note.GNU-stack noalloc noexec nowrite progbits
