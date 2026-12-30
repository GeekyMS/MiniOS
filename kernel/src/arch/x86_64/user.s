// Running a program, and coming back when it stops. Layout of the context:
// `Context` in mod.rs, whose first 22 words are what the door stack holds
// for a program (see `__from_program` in vectors.s).

.set FRAME, 22 * 8
.set FRAME_CODE_SEGMENT, 18 * 8
.set FRAME_FLAGS, 19 * 8
.set FRAME_STACK_SEGMENT, 21 * 8
.set PROGRAM_CODE, 0x23
.set PROGRAM_DATA, 0x1b
// The flags a program may set for itself: the results of arithmetic and
// the direction of string instructions. Everything else is fixed:
// interrupts on, no single steps, no ports, no switching SMAP off.
.set PROGRAM_FLAGS, 0xcd5
.set FLAGS_ALWAYS, 0x202

// enter_program(rdi: the program's context). Called with interrupts off.
// Returns when the program has asked, failed or been interrupted, with
// the context filled in.
.text
.global enter_program
enter_program:
    push    rbx
    push    rbp
    push    r12
    push    r13
    push    r14
    push    r15
    push    rdi
    mov     [rip + __kernel_stack], rsp

    // Its registers go on the door stack, as the processor and
    // `__from_program` would have left them.
    mov     rsi, rdi
    lea     rdi, [rip + __door_stack_end - FRAME]
    mov     ecx, 22
    rep     movsq
    lea     rsp, [rip + __door_stack_end - FRAME]
    mov     qword ptr [rsp + FRAME_CODE_SEGMENT], PROGRAM_CODE
    mov     qword ptr [rsp + FRAME_STACK_SEGMENT], PROGRAM_DATA
    mov     rax, [rsp + FRAME_FLAGS]
    and     rax, PROGRAM_FLAGS
    or      rax, FLAGS_ALWAYS
    mov     [rsp + FRAME_FLAGS], rax
    // Nothing another program left in the segment registers gets through.
    xor     eax, eax
    mov     ds, ax
    mov     es, ax
    mov     fs, ax
    mov     gs, ax
    mov     rax, [rsi]                  // its page tables, after the frame
    jmp     __door_enter

// From vectors.s, on the door stack, the program's registers saved there
// and the kernel's tables back.
.global __back_in_kernel
__back_in_kernel:
    mov     rsi, rsp
    mov     rsp, [rip + __kernel_stack]
    mov     rdi, [rsp]                  // the context
    mov     ecx, 22
    rep     movsq
    mov     rax, cr2
    mov     [rdi + 8], rax              // `address`, after the tables
    // WHY: the door stack is in every program's tables. Nothing of this
    // program may be left there for the next one to find.
    lea     rdi, [rip + __door_stack_end - FRAME]
    mov     ecx, 22
    xor     eax, eax
    rep     stosq
    cld
    pop     rdi
    pop     r15
    pop     r14
    pop     r13
    pop     r12
    pop     rbp
    pop     rbx
    ret

.section .bss
.balign 8
__kernel_stack:
    .skip   8

// Everything the processor itself needs while a program runs, mapped in
// every program's tables but only for the kernel (D121).
.section .door.data, "aw"
.balign 4096
// The segments. Only the kernel's and the programs' kinds matter in 64-bit
// mode. The task state is filled in by `descriptors.rs`. Writable: the
// processor marks entries.
.global __gdt
__gdt:
    .quad   0
    .quad   0x00209b0000000000          // 0x08 kernel code
    .quad   0x0000930000000000          // 0x10 kernel data
    .quad   0x0000f30000000000          // 0x18 program data
    .quad   0x0020fb0000000000          // 0x20 program code
    .quad   0, 0                        // 0x28 task state
__gdt_end:
.balign 8
    .word   0, 0, 0
.global __gdt_pointer
__gdt_pointer:
    .word   __gdt_end - __gdt - 1
    .quad   __gdt
// The task state, filled in by `descriptors.rs`.
.balign 16
.global __task_state
__task_state:
    .skip   104
// The kernel's page tables, for the way back.
.balign 8
.global __kernel_tables
__kernel_tables:
    .quad   0
.balign 4096
.global __interrupt_table
__interrupt_table:
    .skip   4096
// Where the processor saves a program's frame when it enters the kernel.
.global __door_stack_end
.global __door_frame
    .skip   4096 - FRAME
__door_frame:
    .skip   FRAME
__door_stack_end:
// For hardware alarms, faults while handling a fault, and memory errors.
.global __alarm_stack_end
    .skip   4096
__alarm_stack_end:
