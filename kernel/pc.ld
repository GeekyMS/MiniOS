/* The PC kernel. Our loader (D111) copies each part to its physical address
   (AT below) and enters at _start, KERNEL_BASE higher (see paging.rs). */
KERNEL_BASE = 0xffffff8000000000;
ENTRY(_start)

SECTIONS
{
    . = KERNEL_BASE + 0x100000;
    __text_start = .;
    .text : AT(ADDR(.text) - KERNEL_BASE) { KEEP(*(.text.boot)) *(.text .text.*) }
    /* The door (D121): the only kernel pages in a program's tables, so
       each part has pages of its own. */
    . = ALIGN(4096);
    __door_code_start = .;
    .door.text : AT(ADDR(.door.text) - KERNEL_BASE) { KEEP(*(.door.text)) }
    . = ALIGN(4096);
    __door_code_end = .;
    __text_end = .;

    .rodata : AT(ADDR(.rodata) - KERNEL_BASE) {
        *(.rodata .rodata.* .data.rel.ro .data.rel.ro.* .got .got.*)
    }
    . = ALIGN(4096);
    __rodata_end = .;

    .data : AT(ADDR(.data) - KERNEL_BASE) { *(.data .data.*) }
    . = ALIGN(4096);
    __door_data_start = .;
    .door.data : AT(ADDR(.door.data) - KERNEL_BASE) { KEEP(*(.door.data)) }
    . = ALIGN(4096);
    __door_data_end = .;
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

/* board::pc::IMAGE_LIMIT */
ASSERT(__image_end - KERNEL_BASE <= 8M, "kernel too big for its place")
