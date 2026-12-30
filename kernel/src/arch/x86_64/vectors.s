// Where the processor goes on an exception or interrupt. Each entry pushes
// its number (and a zero where the processor pushes no error code) so that
// every path sees the same layout. The table of entries is at the end.
//
// The door (D121): while a program runs, its page tables hold only the
// `.door.text` and `.door.data` sections of the kernel. So everything here
// that can run before the kernel's tables are back lives in `.door.text`,
// and touches nothing outside the door.

.macro WITH_ERROR v                     // the processor pushed an error code
__vector_\v:
    push    \v
    jmp     __exception
.endm

.macro WITHOUT_ERROR v
__vector_\v:
    push    0
    push    \v
    jmp     __exception
.endm

// Always the kernel's fault or the machine's, even if a program was running:
// a hardware alarm, a fault while handling a fault, a memory error.
.macro FATAL v
__vector_\v:
    .if \v != 8
    push    0
    .endif
    push    \v
    jmp     __fatal
.endm

.macro INTERRUPT v
__vector_\v:
    push    0
    push    \v
    jmp     __interrupt
.endm

.section .door.text, "ax"
.irp v, 0,1,3,4,5,6,7,9,15,16,19,20,22,23,24,25,26,27,28,31
    WITHOUT_ERROR \v
.endr
.irp v, 10,11,12,13,14,17,21,29,30
    WITH_ERROR \v
.endr
.irp v, 2,8,18
    FATAL \v
.endr
// Timer, serial port, keyboard, the old interrupt chips' false alarms, and
// the local interrupt controller's.
.irp v, 32,33,34,39,47,255
    INTERRUPT \v
.endr
// A program's request (D120): the only entry a program may call.
__vector_128:
    push    0
    push    128
    jmp     __exception
// Every other number: nothing should ever send it.
__vector_other:
    push    0
    push    256
    jmp     __fatal

// WHY: a program may have set the flag that switches off SMAP, and the
// processor keeps it on the way in. Cleared before anything else.
__exception:
    clac
    cld
    test    byte ptr [rsp + 24], 3      // the code segment it came from
    jnz     __from_program
    // fall through: the kernel's own fault

// May come with a program's tables in force (a hardware alarm while a
// program ran), so the kernel's come back first. The stack held the
// processor's frame a moment ago, so it can take one more word.
__fatal:
    clac
    cld
    push    rax
    mov     rax, [rip + __kernel_tables]
    mov     cr3, rax
    pop     rax
    jmp     __kernel_fault

__interrupt:
    clac
    cld
    test    byte ptr [rsp + 24], 3
    jnz     __from_program
    jmp     __kernel_interrupted

// A program asked, failed or was interrupted. On the door stack: the
// processor's frame, the error code and the number. Its registers are
// saved under them, in the order `Context` in mod.rs has, then the
// kernel's tables come back.
__from_program:
    push    rax
    push    rbx
    push    rcx
    push    rdx
    push    rsi
    push    rdi
    push    rbp
    push    r8
    push    r9
    push    r10
    push    r11
    push    r12
    push    r13
    push    r14
    push    r15
    mov     rax, [rip + __kernel_tables]
    mov     cr3, rax
    jmp     __back_in_kernel

// Last part of `enter_program`: rax = the program's tables, rsp = its
// registers on the door stack.
__door_enter:
    mov     cr3, rax
    pop     r15
    pop     r14
    pop     r13
    pop     r12
    pop     r11
    pop     r10
    pop     r9
    pop     r8
    pop     rbp
    pop     rdi
    pop     rsi
    pop     rdx
    pop     rcx
    pop     rbx
    pop     rax
    add     rsp, 16                     // number and error code
    iretq

// From here on the kernel's tables are in force.
.text

// Layout: `Fault` in mod.rs. Never returns.
// WHY: the crash frame is a fixed place, not the stack, because a broken
// stack may be the very reason we are here.
__kernel_fault:
    cli
    mov     [rip + __crash_frame], rax
    lea     rax, [rip + __crash_frame]
    mov     [rax + 8], rbx
    mov     [rax + 16], rcx
    mov     [rax + 24], rdx
    mov     [rax + 32], rsi
    mov     [rax + 40], rdi
    mov     [rax + 48], rbp
    mov     [rax + 56], r8
    mov     [rax + 64], r9
    mov     [rax + 72], r10
    mov     [rax + 80], r11
    mov     [rax + 88], r12
    mov     [rax + 96], r13
    mov     [rax + 104], r14
    mov     [rax + 112], r15
    pop     qword ptr [rax + 120]       // vector
    pop     qword ptr [rax + 128]       // error code
    pop     qword ptr [rax + 136]       // where
    pop     qword ptr [rax + 144]       // code segment
    pop     qword ptr [rax + 152]       // flags
    pop     qword ptr [rax + 160]       // stack
    pop     qword ptr [rax + 168]       // stack segment
    mov     rbx, cr2
    mov     [rax + 176], rbx            // the address involved, if any
    lea     rsp, [rip + __crash_stack_end]
    xor     ebp, ebp
    mov     rdi, rax
    call    rust_fault
    jmp     __park

// Rust keeps rbx, rbp and r12 to r15 intact by itself; the rest is saved
// here. The processor aligned the stack to 16 before its 5 words, so after
// 2 + 9 more it is aligned again for the call.
__kernel_interrupted:
    push    rax
    push    rcx
    push    rdx
    push    rsi
    push    rdi
    push    r8
    push    r9
    push    r10
    push    r11
    mov     rdi, [rsp + 72]             // the vector
    call    rust_irq
    pop     r11
    pop     r10
    pop     r9
    pop     r8
    pop     rdi
    pop     rsi
    pop     rdx
    pop     rcx
    pop     rax
    add     rsp, 16
    iretq

// Pairs of (vector, entry), then the entry for all others.
.section .rodata
.balign 8
.global __vector_table
__vector_table:
.irp v, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,39,47,128,255
    .quad   \v, __vector_\v
.endr
.global __vector_other_entry
__vector_other_entry:
    .quad   __vector_other

.section .bss
.balign 16
__crash_frame:
    .skip   192
