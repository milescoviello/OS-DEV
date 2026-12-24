OUTPUT_FORMAT(elf64-x86-64)

KERNEL_PHYS_ADDR = 1M;
KERNEL_VMA       = 0xFFFFFFFF80000000;
KERNEL_LOAD_ADDR = KERNEL_VMA + KERNEL_PHYS_ADDR;

/* The loader jumps to the entry with paging off, and the 32-bit container cuts a high address short. */
_start_phys = _start - KERNEL_VMA;
ENTRY(_start_phys)

SECTIONS
{
    . = KERNEL_LOAD_ADDR;

    .boot : AT(ADDR(.boot) - KERNEL_VMA) {
        *(.multiboot)
    }

    .text : AT(ADDR(.text) - KERNEL_VMA) ALIGN(4K) {
        _kimage_start = .;
        *(.text*)
    }

    .rodata : AT(ADDR(.rodata) - KERNEL_VMA) ALIGN(4K) {
        _srodata = .;
        *(.rodata*)
        _kimage_end = .;
    }

    .relro : AT(ADDR(.relro) - KERNEL_VMA) {
        *(.data.rel.ro* .got .got.plt)
    }

    .data : AT(ADDR(.data) - KERNEL_VMA) ALIGN(4K) {
        _sdata = .;
        *(.data*)
    }

    /* The eBPF JIT and the module loader write code here, so this range alone stays writable and executable. */
    .jitexec (NOLOAD) : AT(ADDR(.jitexec) - KERNEL_VMA) ALIGN(4K) {
        _jitexec_start = .;
        *(.jitexec*)
        . = ALIGN(4K);
        _jitexec_end = .;
    }

    /* ISA DMA reaches only the first 16 MiB, and the large arenas in .bss end above that. */
    .lowbss (NOLOAD) : AT(ADDR(.lowbss) - KERNEL_VMA) ALIGN(4K) {
        *(.lowbss*)
    }

    .bss : AT(ADDR(.bss) - KERNEL_VMA) ALIGN(4K) {
        *(COMMON)
        *(.bss*)
    }

    kernel_end = .;

    /DISCARD/ : {
        *(.eh_frame)
        *(.note*)
        *(.comment)
    }
}
