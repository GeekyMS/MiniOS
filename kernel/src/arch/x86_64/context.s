// switch_stacks(rdi: where to save this thread's stack pointer,
//               rsi: the stack pointer of the thread to continue)
// Returns in the other thread. Rust has already saved every register that
// a function call may change, so only the rest is kept here.
.text
.global switch_stacks
switch_stacks:
    push    rbp
    push    rbx
    push    r12
    push    r13
    push    r14
    push    r15
    mov     [rdi], rsp
    mov     rsp, rsi
    pop     r15
    pop     r14
    pop     r13
    pop     r12
    pop     rbx
    pop     rbp
    ret

// Where a new thread "returns" to: see `first_frame` in mod.rs. The stack
// is 16-aligned here, so the call below leaves it as Rust expects.
.global begin_thread
begin_thread:
    mov     rdi, r12
    mov     rsi, r13
    call    rust_thread
    jmp     __park
