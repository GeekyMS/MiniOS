/* The Pi firmware loads the kernel at physical 0x80000 and jumps to its first
   byte. The kernel's own addresses are KERNEL_BASE higher (see paging.rs). */
KERNEL_BASE = 0xffffff8000000000;
ENTRY(_start_physical)

SECTIONS
{
    . = KERNEL_BASE + 0x80000;
    __text_start = .;
    .text : AT(ADDR(.text) - KERNEL_BASE) { KEEP(*(.text.boot)) *(.text .text.*) }
    . = ALIGN(4096);
    __text_end = .;

    .rodata : AT(ADDR(.rodata) - KERNEL_BASE) {
        *(.rodata .rodata.* .data.rel.ro .data.rel.ro.* .got .got.*)
    }
    . = ALIGN(4096);
    __rodata_end = .;

    .data : AT(ADDR(.data) - KERNEL_BASE) { *(.data .data.*) }
    . = ALIGN(4096);
    .bss (NOLOAD) : AT(ADDR(.bss) - KERNEL_BASE) {
        __bss_start = .;
        *(.bss .bss.* COMMON)
    }
    . = ALIGN(4096);
    __data_end = .;

    /* Each area below has an unmapped guard page on both sides. */
    . += 4096;
    __stack_start = .;
    . += 64K;
    __stack_end = .;
    . += 4096;
    __crash_stack_start = .;
    . += 16K;
    __crash_stack_end = .;
    . += 4096;
    __heap_start = .;
    . += 1M;
    __heap_end = .;
    . += 4096;
    __image_end = .;

    /DISCARD/ : { *(.comment) *(.eh_frame*) *(.note*) }
}

_start_physical = _start - KERNEL_BASE;
/* boot.s maps this much to get started. */
ASSERT(__image_end - KERNEL_BASE <= 4M, "kernel too big for the boot page tables")
