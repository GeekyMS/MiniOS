// Running a program, and coming back when it stops. Layout of the context:
// `Context` in mod.rs.

// enter_program(x0: the program's context) -> x0: 0 if the program made a
// request or failed, 1 if it was interrupted.
// Saves what the kernel needs to continue, then switches to the program.
// Called with interrupts masked.
.text
.global enter_program
enter_program:
    sub     sp, sp, #112
    stp     x19, x20, [sp]
    stp     x21, x22, [sp, #16]
    stp     x23, x24, [sp, #32]
    stp     x25, x26, [sp, #48]
    stp     x27, x28, [sp, #64]
    stp     x29, x30, [sp, #80]
    str     x0, [sp, #96]               // for the way back

    ldr     x1, [x0, #280]              // its memory, and only its
    msr     ttbr0_el1, x1
    ldp     x1, x2, [x0, #248]
    msr     sp_el0, x1
    msr     elr_el1, x2
    // Only the condition flags come from the context. The rest is fixed:
    // EL0, 64-bit, interrupts on. A program can never set them.
    ldr     x1, [x0, #264]
    and     x1, x1, #0xf0000000
    msr     spsr_el1, x1
    ldr     x1, [x0, #272]
    msr     tpidr_el0, x1
    isb

    // Every register gets the program's own value: nothing of the kernel's
    // goes out.
    ldp     x2, x3, [x0, #16]
    ldp     x4, x5, [x0, #32]
    ldp     x6, x7, [x0, #48]
    ldp     x8, x9, [x0, #64]
    ldp     x10, x11, [x0, #80]
    ldp     x12, x13, [x0, #96]
    ldp     x14, x15, [x0, #112]
    ldp     x16, x17, [x0, #128]
    ldp     x18, x19, [x0, #144]
    ldp     x20, x21, [x0, #160]
    ldp     x22, x23, [x0, #176]
    ldp     x24, x25, [x0, #192]
    ldp     x26, x27, [x0, #208]
    ldp     x28, x29, [x0, #224]
    ldr     x30, [x0, #240]
    ldp     x0, x1, [x0]
    eret
    // Never reached: stops the processor guessing its way past `eret`.
    dsb     nsh
    isb

// From vectors.s, on the kernel stack `enter_program` left, with the
// program's x0 and x1 pushed and x1 = why it stopped.
.global __from_program
__from_program:
    ldr     x0, [sp, #112]              // the context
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
    str     x30, [x0, #240]
    ldp     x2, x3, [sp], #16
    stp     x2, x3, [x0]
    mrs     x2, sp_el0
    mrs     x3, elr_el1
    stp     x2, x3, [x0, #248]
    mrs     x2, spsr_el1
    mrs     x3, tpidr_el0
    stp     x2, x3, [x0, #264]
    mrs     x2, esr_el1
    mrs     x3, far_el1
    stp     x2, x3, [x0, #288]

    // Out of view again before any kernel code runs (D68).
    ldr     x2, =__no_program_memory
    ldr     x3, =KERNEL_BASE
    sub     x2, x2, x3
    msr     ttbr0_el1, x2
    isb

    mov     x0, x1
    ldp     x19, x20, [sp]
    ldp     x21, x22, [sp, #16]
    ldp     x23, x24, [sp, #32]
    ldp     x25, x26, [sp, #48]
    ldp     x27, x28, [sp, #64]
    ldp     x29, x30, [sp, #80]
    add     sp, sp, #112
    ret
