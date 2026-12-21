// First code to run. The firmware enters at EL2 with the MMU off, so this
// runs at physical addresses. `adr` and `adrp` give physical addresses here,
// `ldr x, =symbol` the kernel's final ones.
.section .text.boot, "ax"
.global _start
_start:
    msr     daifset, #0xf               // no interrupts during boot

    // Only core 0 continues.
    mrs     x0, mpidr_el1
    tst     x0, #0xff
    b.ne    __park

    // Fail closed: anything but EL2 is not a boot we understand.
    mrs     x0, CurrentEL
    cmp     x0, #(2 << 2)
    b.ne    __park

    // Until the serial port works, any exception just stops the core.
    adr     x0, __park_vectors
    msr     vbar_el2, x0
    ldr     x0, =__park_vectors
    msr     vbar_el1, x0

    // EL1 is 64-bit (RW, bit 31). Calls to EL2 and, through TSC (bit 19), to
    // the firmware at EL3 both end in the parking vectors above.
    ldr     x0, =0x80080000
    msr     hcr_el2, x0
    msr     hstr_el2, xzr
    mov     x0, #0x33ff                 // nothing trapped to EL2
    msr     cptr_el2, x0
    mov     x0, #3                      // EL1 may use the timer
    msr     cnthctl_el2, x0
    msr     cntvoff_el2, xzr

    msr     cpacr_el1, xzr              // floating point trapped (D44)

    // Programs may not read the clock or the performance counters, which
    // help timing attacks, and get no debug features or leftover values.
    msr     cntkctl_el1, xzr
    msr     pmuserenr_el0, xzr
    msr     mdscr_el1, xzr
    msr     tpidr_el0, xzr
    msr     tpidrro_el0, xzr

    // Zero everything that is not loaded: variables, stacks and heap.
    adrp    x0, __bss_start
    add     x0, x0, :lo12:__bss_start
    adrp    x1, __heap_end
1:  stp     xzr, xzr, [x0], #16
    cmp     x0, x1
    b.lo    1b

    // Temporary page tables: the first 4 MB, at its physical address and at
    // KERNEL_BASE. Nothing is protected yet; `memory::init` replaces them
    // with the real rules before anything else happens.
    adrp    x0, __boot_level_1
    adrp    x1, __boot_level_2
    orr     x2, x1, #3                  // link to the next table
    str     x2, [x0]
    mov     x2, #0x701                  // 2 MB block, normal memory
    str     x2, [x1]
    add     x2, x2, #0x200000
    str     x2, [x1, #8]
    msr     ttbr0_el1, x0
    msr     ttbr1_el1, x0
    mov     x0, #0x04ff                 // type 0: cached, type 1: device
    msr     mair_el1, x0
    // 4 KB pages, 39-bit addresses in both halves, cached table walks.
    ldr     x0, =0xb5193519
    msr     tcr_el1, x0
    dsb     sy
    ic      iallu
    tlbi    alle1
    dsb     sy
    isb

    // EL1 starts with the MMU, caches and stack alignment checks on.
    ldr     x0, =0x30d0180d
    msr     sctlr_el1, x0
    ldr     x0, =__stack_end
    msr     sp_el1, x0

    mov     x0, #0x3c5                  // EL1, its own stack, interrupts masked
    msr     spsr_el2, x0
    ldr     x0, =rust_entry
    msr     elr_el2, x0
    mov     x29, xzr
    mov     x30, xzr
    isb
    eret

// Stops the calling core for good.
.global __park
__park:
    wfe
    b       __park

.balign 2048
__park_vectors:
.rept 16
    .balign 128
    msr     daifset, #0xf
    b       __park
.endr

.section .bss
.balign 4096
__boot_level_1:
    .skip   4096
__boot_level_2:
    .skip   4096
