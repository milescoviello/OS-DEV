.set KERNEL_MEMORY, 0xFFFFFFFF80000000
.set PRESENT_WRITABLE, 0b11
.set HUGE, 1 << 7

.pushsection .multiboot, "a"
.balign 4
.set FIRST_MAGIC, 0x1BADB002
.set FIRST_FLAGS, 1 << 0 | 1 << 1 | 1 << 2
.long FIRST_MAGIC, FIRST_FLAGS, -(FIRST_MAGIC + FIRST_FLAGS)
.long 0, 0, 0, 0, 0
.long 0, 2560, 1440, 32

# GRUB hands over a framebuffer only through this header's tag; QEMU's loader reads only the first header.
.balign 8
second_header:
.set SECOND_MAGIC, 0xE85250D6
.set SECOND_LEN, second_header_end - second_header
.long SECOND_MAGIC, 0, SECOND_LEN, -(SECOND_MAGIC + SECOND_LEN)
.short 5, 0
.long 20, 2560, 1440, 32
.balign 8
.short 0, 0
.long 8
second_header_end:
.popsection

# The kernel is linked at KERNEL_MEMORY + 1 MiB and loaded at 1 MiB. Until paging is on, a symbol's address needs
# KERNEL_MEMORY taken away.
.pushsection .text
.code32
.globl _start
_start:
    movl $(stack_top - KERNEL_MEMORY), %esp
    movl %ebx, %edi
    movl %eax, %esi

    movb $'0', %cl
    cmpl $0x2BADB002, %esi
    je 1f
    cmpl $0x36D76289, %esi
    jne stop
1:
    movb $'1', %cl
    pushfl
    popl %eax
    movl %eax, %edx
    xorl $(1 << 21), %eax
    pushl %eax
    popfl
    pushfl
    popl %eax
    pushl %edx
    popfl
    cmpl %edx, %eax
    je stop

    movl $0x80000000, %eax
    cpuid
    movb $'2', %cl
    cmpl $0x80000001, %eax
    jb stop
    movl $0x80000001, %eax
    cpuid
    movb $'2', %cl
    testl $(1 << 29), %edx
    jz stop
    # Setting the no-execute bit in EFER faults on a CPU without it.
    andl $(1 << 20), %edx
    movl %edx, %ebx

    # Only the first GiB: mapping all 4 GiB as cached memory covers the interrupt controllers at 0xFEC00000, whose
    # acknowledgements then never arrive.
    movl $(low_gibibyte - KERNEL_MEMORY), %edx
    movl $(HUGE | PRESENT_WRITABLE), %eax
    xorl %ecx, %ecx
1:
    movl %eax, (%edx, %ecx, 8)
    addl $(1 << 21), %eax
    incl %ecx
    cmpl $512, %ecx
    jne 1b
    movl $(low_gibibyte - KERNEL_MEMORY + PRESENT_WRITABLE), %eax
    movl %eax, low_table - KERNEL_MEMORY
    movl %eax, high_table - KERNEL_MEMORY + 510 * 8
    movl $(low_table - KERNEL_MEMORY + PRESENT_WRITABLE), first_table - KERNEL_MEMORY
    movl $(high_table - KERNEL_MEMORY + PRESENT_WRITABLE), first_table - KERNEL_MEMORY + 511 * 8

    movl $(first_table - KERNEL_MEMORY), %eax
    movl %eax, %cr3
    movl %cr4, %eax
    orl $(1 << 5), %eax
    movl %eax, %cr4
    movl $0xC0000080, %ecx
    rdmsr
    orl $(1 << 8), %eax
    testl %ebx, %ebx
    jz 1f
    orl $(1 << 11), %eax
1:
    wrmsr
    movl %cr0, %eax
    orl $(1 << 31), %eax
    movl %eax, %cr0
    lgdtl low_pointer - KERNEL_MEMORY
    ljmp $8, $(long_mode - KERNEL_MEMORY)

stop:
    movl $0x4F524F45, 0xB8000
    movl $0x4F3A4F52, 0xB8004
    movl $0x4F204F20, 0xB8008
    movb %cl, 0xB800A
1:
    hlt
    jmp 1b

.code64
long_mode:
    movabsq $1f, %rax
    jmp *%rax
1:
    lgdt high_pointer(%rip)
    movw $16, %ax
    movw %ax, %ss
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %fs
    movw %ax, %gs
    leaq stack_top(%rip), %rsp
    call {start_kernel}
.popsection

.pushsection .rodata
.balign 8
segments:
    .quad 0
    .quad 1 << 43 | 1 << 44 | 1 << 47 | 1 << 53
    .quad 1 << 41 | 1 << 44 | 1 << 47
high_pointer:
    .short high_pointer - segments - 1
    .quad segments
low_pointer:
    .short high_pointer - segments - 1
    .quad segments - KERNEL_MEMORY
.popsection

.pushsection .bss
.balign 4096
first_table: .skip 4096
low_table: .skip 4096
high_table: .skip 4096
low_gibibyte: .skip 4096
.globl stack_guard, stack_bottom, stack_top
stack_guard: .skip 4096
stack_bottom: .skip 262144
stack_top:
.popsection
