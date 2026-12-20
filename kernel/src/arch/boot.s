// First code to run. The firmware enters at EL2 with the MMU off.
.section .text.boot, "ax"
.global _start
_start:
    msr     daifset, #0xf               // no interrupts until B2

    // Only core 0 continues.
    mrs     x0, mpidr_el1
    tst     x0, #0xff
    b.ne    __park

    // Fail closed: anything but EL2 is not a boot we understand.
    mrs     x0, CurrentEL
    cmp     x0, #(2 << 2)
    b.ne    __park

    // Any exception stops the core until B2 adds real handlers.
    adr     x0, __park_vectors
    msr     vbar_el2, x0
    msr     vbar_el1, x0

    // EL1 is 64-bit (RW, bit 31) and cannot call back up to EL2 (HCD, bit 29).
    mov     x0, #0xa0000000
    msr     hcr_el2, x0
    msr     hstr_el2, xzr
    mov     x0, #0x33ff                 // nothing trapped to EL2
    msr     cptr_el2, x0
    mov     x0, #3                      // EL1 may use the timer (B2)
    msr     cnthctl_el2, x0
    msr     cntvoff_el2, xzr

    // Known EL1 state: MMU and caches off, floating point trapped (D44).
    ldr     x0, =0x30d00800
    msr     sctlr_el1, x0
    msr     cpacr_el1, xzr

    ldr     x0, =__stack_top
    msr     sp_el1, x0

    ldr     x0, =__bss_start
    ldr     x1, =__bss_end
1:  cmp     x0, x1
    b.hs    2f
    stp     xzr, xzr, [x0], #16
    b       1b
2:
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
