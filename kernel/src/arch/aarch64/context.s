// switch_stacks(x0: where to save this thread's stack pointer,
//               x1: the stack pointer of the thread to continue)
// Returns in the other thread. Rust has already saved every register that
// a function call may change, so only the rest is kept here.
.text
.global switch_stacks
switch_stacks:
    sub     sp, sp, #96
    stp     x19, x20, [sp]
    stp     x21, x22, [sp, #16]
    stp     x23, x24, [sp, #32]
    stp     x25, x26, [sp, #48]
    stp     x27, x28, [sp, #64]
    stp     x29, x30, [sp, #80]
    mov     x2, sp
    str     x2, [x0]
    mov     sp, x1
    ldp     x19, x20, [sp]
    ldp     x21, x22, [sp, #16]
    ldp     x23, x24, [sp, #32]
    ldp     x25, x26, [sp, #48]
    ldp     x27, x28, [sp, #64]
    ldp     x29, x30, [sp, #80]
    add     sp, sp, #96
    ret

// Where a new thread "returns" to: see `threads::first_frame`.
.global begin_thread
begin_thread:
    mov     x0, x19
    mov     x1, x20
    bl      rust_thread
    b       __park
