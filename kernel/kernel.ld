/* The Pi firmware loads the kernel at 0x80000 and jumps to its first byte. */
ENTRY(_start)

SECTIONS
{
    . = 0x80000;
    /* The stack grows down from here, into memory that is otherwise unused.
       There is no guard page until the MMU is on (B3). */
    __stack_top = .;

    .text : { KEEP(*(.text.boot)) *(.text .text.*) }
    . = ALIGN(4096);
    .rodata : { *(.rodata .rodata.*) }
    . = ALIGN(4096);
    .data : { *(.data .data.*) }
    . = ALIGN(16);
    .bss (NOLOAD) : {
        __bss_start = .;
        *(.bss .bss.* COMMON)
        . = ALIGN(16);
        __bss_end = .;
    }

    /DISCARD/ : { *(.comment) *(.eh_frame*) *(.note*) }
}
