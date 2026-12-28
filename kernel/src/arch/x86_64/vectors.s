// Where the processor goes on an exception or interrupt. Each entry pushes
// its number (and a zero where the processor pushes no error code) so that
// both paths see the same layout. The table of entries is at the end.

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

.macro INTERRUPT v
__vector_\v:
    push    0
    push    \v
    jmp     __interrupt
.endm

.text
.irp v, 0,1,2,3,4,5,6,7,9,15,16,18,19,20,22,23,24,25,26,27,28,31
    WITHOUT_ERROR \v
.endr
.irp v, 8,10,11,12,13,14,17,21,29,30
    WITH_ERROR \v
.endr
// Timer, serial port, the old interrupt chips' false alarms, and the local
// interrupt controller's.
.irp v, 32,33,39,47,255
    INTERRUPT \v
.endr
// Every other number: nothing should ever send it.
__vector_other:
    push    0
    push    256
    jmp     __exception

// Layout: `Fault` in mod.rs. Never returns.
// WHY: the crash frame is a fixed place, not the stack, because a broken
// stack may be the very reason we are here.
__exception:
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
__interrupt:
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
    cld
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
.irp v, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,39,47,255
    .quad   \v, __vector_\v
.endr
.global __vector_other_entry
__vector_other_entry:
    .quad   __vector_other

.section .bss
.balign 16
__crash_frame:
    .skip   192
