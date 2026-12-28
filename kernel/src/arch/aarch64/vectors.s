// Where the processor jumps on an exception: four groups (which stack was in
// use, and where it came from) of four kinds (fault, IRQ, FIQ, SError).

// Records x0 and x1 in the crash frame, then joins the common path.
// WHY: it must not touch the current stack, because a broken stack may be
// the very reason we are here.
.macro FATAL vector
    .balign 128
    msr     daifset, #0xf
    msr     tpidr_el1, x0
    ldr     x0, =__crash_frame
    str     x1, [x0, #8]
    mov     x1, #\vector
    b       __fatal
.endm

.text
.balign 2048
.global __vectors
__vectors:
    FATAL 0
    FATAL 1
    FATAL 2
    FATAL 3

    FATAL 4                             // kernel fault
    .balign 128                         // kernel interrupted
    b       __irq
    FATAL 6
    FATAL 7                             // hardware memory error

    .balign 128                         // a program asked or failed
    stp     x0, x1, [sp, #-16]!
    mov     x1, #0
    b       __from_program
    .balign 128                         // a program was interrupted
    stp     x0, x1, [sp, #-16]!
    mov     x1, #1
    b       __from_program
    FATAL 10
    FATAL 11
    FATAL 12
    FATAL 13
    FATAL 14
    FATAL 15

// Layout: `Fault` in mod.rs.
__fatal:
    str     x1, [x0, #288]              // vector
    adr     x1, __park_vectors          // a fault from here on just stops
    msr     vbar_el1, x1
    isb
    mrs     x1, tpidr_el1               // the original x0
    str     x1, [x0]
    stp     x2, x3, [x0, #16]
    stp     x4, x5, [x0, #32]
    stp     x6, x7, [x0, #48]
    stp     x8, x9, [x0, #64]
    stp     x10, x11, [x0, #80]
    stp     x12, x13, [x0, #96]
    stp     x14, x15, [x0, #112]
    stp     x16, x17, [x0, #128]
    stp     x18, x19, [x0, #144]
    stp     x20, x21, [x0, #160]
    stp     x22, x23, [x0, #176]
    stp     x24, x25, [x0, #192]
    stp     x26, x27, [x0, #208]
    stp     x28, x29, [x0, #224]
    mov     x1, sp
    stp     x30, x1, [x0, #240]
    mrs     x1, elr_el1
    mrs     x2, spsr_el1
    stp     x1, x2, [x0, #256]
    mrs     x1, esr_el1
    mrs     x2, far_el1
    stp     x1, x2, [x0, #272]

    ldr     x1, =__crash_stack_end
    mov     sp, x1
    mov     x29, xzr
    mov     x30, xzr
    bl      rust_fault
    b       __park

// Rust code keeps x19-x28 intact by itself; everything else is saved here.
__irq:
    sub     sp, sp, #176
    stp     x0, x1, [sp]
    stp     x2, x3, [sp, #16]
    stp     x4, x5, [sp, #32]
    stp     x6, x7, [sp, #48]
    stp     x8, x9, [sp, #64]
    stp     x10, x11, [sp, #80]
    stp     x12, x13, [sp, #96]
    stp     x14, x15, [sp, #112]
    stp     x16, x17, [sp, #128]
    stp     x18, x30, [sp, #144]
    mrs     x0, elr_el1
    mrs     x1, spsr_el1
    stp     x0, x1, [sp, #160]
    bl      rust_irq
    ldp     x0, x1, [sp, #160]
    msr     elr_el1, x0
    msr     spsr_el1, x1
    ldp     x2, x3, [sp, #16]
    ldp     x4, x5, [sp, #32]
    ldp     x6, x7, [sp, #48]
    ldp     x8, x9, [sp, #64]
    ldp     x10, x11, [sp, #80]
    ldp     x12, x13, [sp, #96]
    ldp     x14, x15, [sp, #112]
    ldp     x16, x17, [sp, #128]
    ldp     x18, x30, [sp, #144]
    ldp     x0, x1, [sp]
    add     sp, sp, #176
    eret

.section .bss
.balign 16
__crash_frame:
    .skip   304
