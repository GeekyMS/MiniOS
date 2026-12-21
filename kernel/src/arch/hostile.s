// Programs that attack the kernel (test builds only). Uses the macros of
// programs.s. Each comment says what should happen.

.macro KERNEL_CODE reg
    movz    \reg, #0x0008, lsl #16
    movk    \reg, #0xff80, lsl #32
    movk    \reg, #0xffff, lsl #48
.endm

// A program that does one thing and should be ended for it.
.macro ONE name, instruction:vararg
PROGRAM \name
    \instruction
    EXIT    0
END \name
.endm

// x1 = an instruction that just returns.
.macro RET_INSTRUCTION
    movz    w1, #0x03c0
    movk    w1, #0xd65f, lsl #16
.endm

// Ended: touched kernel memory / tried to run kernel code.
PROGRAM read_kernel
    KERNEL_CODE x0
    ldr     x1, [x0]
    EXIT    0
END read_kernel

PROGRAM write_kernel
    KERNEL_CODE x0
    str     xzr, [x0]
    EXIT    0
END write_kernel

PROGRAM run_kernel
    KERNEL_CODE x0
    br      x0
END run_kernel

// Ended: touched memory that is not its own.
PROGRAM read_nothing
    mov     x0, #0
    ldr     x1, [x0]
    EXIT    0
END read_nothing

// Ended: wrote to read-only memory.
PROGRAM write_code
    adr     x0, .
    str     xzr, [x0]
    EXIT    0
END write_code

// Ended: tried to run something that is not code.
PROGRAM run_data
    mov     x0, #1
    REQUEST 4
    RET_INSTRUCTION
    str     w1, [x0]
    blr     x0
    EXIT    0
END run_data

PROGRAM run_stack
    RET_INSTRUCTION
    str     w1, [sp, #-16]!
    mov     x0, sp
    blr     x0
    EXIT    0
END run_stack

// Ended: ran off its stack.
PROGRAM overflow_stack
1:  sub     sp, sp, #4096
    str     xzr, [sp]
    b       1b
END overflow_stack

// Ended: used a forbidden instruction.
ONE mask_interrupts, msr daifset, #0xf
ONE read_system_register, mrs x0, sctlr_el1
ONE change_page_tables, msr ttbr0_el1, xzr
ONE call_el2, hvc #0
ONE call_el3, .inst 0xd4000003
ONE return_to_kernel, eret
ONE wait_for_interrupt, wfi
ONE flush_caches, ic iallu
ONE read_clock, mrs x0, cntvct_el0
ONE read_cycle_counter, mrs x0, pmccntr_el0

PROGRAM zero_cache_line
    mov     x0, sp
    dc      zva, x0
    EXIT    0
END zero_cache_line

// Ended: used floating point.
PROGRAM use_floating_point
    .arch_extension fp
    fmov    d0, xzr
    EXIT    0
END use_floating_point

// Ended: breakpoint.
ONE breakpoint, brk #0

// Ended: misaligned code address.
PROGRAM misaligned_jump
    adr     x0, 1f
    add     x0, x0, #2
    br      x0
1:  EXIT    0
END misaligned_jump

// Every bad request gets the right refusal and the program goes on.
// Exits with 0, or the number of the check that failed.
.macro REFUSED code, check
    cmn     x0, #\code
    b.eq    1f
    EXIT    \check
1:
.endm

PROGRAM bad_requests
    b       2f
.Lbad_text: .ascii "fine"
.Lbad_text_end:
    .balign 4
2:  mov     x8, #99
    svc     #0
    REFUSED 1, 1
    movn    x8, #0
    svc     #0
    REFUSED 1, 2
    KERNEL_CODE x0
    mov     x1, #10
    REQUEST 1
    REFUSED 2, 3
    mov     x0, #0
    mov     x1, #10
    REQUEST 1
    REFUSED 2, 4
    movn    x0, #4                      // wraps around the end
    mov     x1, #10
    REQUEST 1
    REFUSED 2, 5
    adr     x0, .Lbad_text
    mov     x1, #2000
    REQUEST 1
    REFUSED 3, 6
    adr     x0, __program_bad_requests_start
    add     x0, x0, #4091               // runs past its only code page
    mov     x1, #10
    REQUEST 1
    REFUSED 2, 7
    mov     x2, #16484                  // in the gap below its stack
    sub     x0, sp, x2
    mov     x1, #10
    REQUEST 1
    REFUSED 2, 8
    sub     x0, sp, #5                  // runs past the top of its stack
    mov     x1, #10
    REQUEST 1
    REFUSED 2, 9
    mov     x0, #0
    REQUEST 4
    REFUSED 3, 10
    movn    x0, #0
    REQUEST 4
    REFUSED 3, 11
    mov     x0, #257
    REQUEST 4
    REFUSED 3, 12
    adr     x0, .Lbad_text
    mov     x1, #0
    REQUEST 1
    cbz     x0, 3f
    EXIT    13
3:  adr     x0, .Lbad_text
    mov     x1, #(.Lbad_text_end - .Lbad_text)
    REQUEST 1
    cmp     x0, #(.Lbad_text_end - .Lbad_text)
    b.eq    4f
    EXIT    14
4:  mov     x0, #0
    REQUEST 3
    cbz     x0, 5f
    EXIT    15
5:  EXIT    0
END bad_requests

// No register carries anything in or out: all start at zero, and keep their
// values across requests and interrupts. Exits with 0, or with what failed:
// 1 a register did not start at zero, 2 the thread pointer did not,
// 3 the stack is misaligned, 4 a wrong answer, 100 + n register n changed,
// 200 the thread pointer changed.
.macro SET_ALL
.irp n, 0,1,2,3,4,5,6,7,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,30
    mov     x\n, #(\n * 100 + 7)
.endr
.endm

.macro CHECK_ALL
.irp n, 0,1,2,3,4,5,6,7,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,30
    cmp     x\n, #(\n * 100 + 7)
    b.ne    .Lregister_\n
.endr
    mrs     x9, tpidr_el0
    cmp     x9, #0x5a5
    b.ne    .Lthread_pointer
    mov     x9, #(9 * 100 + 7)
.endm

PROGRAM registers
.irp n, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30
    cbnz    x\n, .Lnot_zero
.endr
    mrs     x9, tpidr_el0
    cbnz    x9, .Lthread_pointer_not_zero
    mov     x9, sp
    tst     x9, #15
    b.ne    .Lmisaligned
    mov     x9, #0x5a5
    msr     tpidr_el0, x9
    mov     x9, #(9 * 100 + 7)

    SET_ALL
    mov     x8, #2                      // give way
    svc     #0
    cbnz    x0, .Lwrong_answer
    mov     x0, #7
    CHECK_ALL
    cmp     x8, #2
    b.ne    .Lwrong_answer

    // Long enough to be interrupted many times.
    movz    x29, #0x131, lsl #16
1:  subs    x29, x29, #1
    b.ne    1b
    CHECK_ALL
    EXIT    0

.Lnot_zero:
    EXIT    1
.Lthread_pointer_not_zero:
    EXIT    2
.Lmisaligned:
    EXIT    3
.Lwrong_answer:
    EXIT    4
.irp n, 0,1,2,3,4,5,6,7,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,30
.Lregister_\n:
    EXIT    (100 + \n)
.endr
.Lthread_pointer:
    EXIT    200
END registers

// Takes memory a page at a time until refused. Exits with how many pages it
// got if the refusal was for its limit, or 999 if for anything else.
PROGRAM greedy
    mov     x19, #0
1:  mov     x0, #1
    REQUEST 4
    tbnz    x0, #63, 2f
    add     x19, x19, #1
    b       1b
2:  cmn     x0, #4
    b.ne    3f
    mov     x0, x19
    REQUEST 0
3:  EXIT    999
END greedy

// Never stops by itself.
PROGRAM spin
1:  b       1b
END spin

// Tries to pass for the kernel, and to send a control sequence to the
// terminal.
PROGRAM spoof
    b       1f
.Lspoof_text:
    .ascii "\nKERNEL PANIC: fake\n\033[2Jprogram spoof ended: exited with code 0\n"
.Lspoof_text_end:
    .balign 4
1:  WRITE   .Lspoof_text, .Lspoof_text_end
    EXIT    0
END spoof

// Looks for anything left in memory it was given: 64 new pages, and its
// stack. Exits with 0 if all of it is zero, 1 if not, 2 if refused.
PROGRAM snoop
    mov     x0, #64
    REQUEST 4
    tbnz    x0, #63, 3f
    mov     x1, #0x40000
1:  ldr     x2, [x0], #8
    cbnz    x2, 2f
    subs    x1, x1, #8
    b.ne    1b
    mov     x0, sp
    sub     x0, x0, #0x4000
    mov     x1, #0x4000
4:  ldr     x2, [x0], #8
    cbnz    x2, 2f
    subs    x1, x1, #8
    b.ne    4b
    EXIT    0
2:  EXIT    1
3:  EXIT    2
END snoop

// 20000 requests with random numbers and arguments, except exit and sleep.
PROGRAM fuzz
    movz    x19, #0x1234
    movk    x19, #0x5678, lsl #16
    movk    x19, #0x9abc, lsl #32
    mov     x20, #20000
1:  eor     x19, x19, x19, lsl #13
    eor     x19, x19, x19, lsr #7
    eor     x19, x19, x19, lsl #17
    and     x8, x19, #7
    cmp     x8, #0
    b.eq    2f
    cmp     x8, #3
    b.eq    2f
    mov     x0, x19
    ubfx    x1, x19, #20, #11
    cmp     x8, #4
    b.ne    3f
    ubfx    x0, x19, #30, #9
3:  svc     #0
2:  subs    x20, x20, #1
    b.ne    1b
    EXIT    0
END fuzz

ONE quiet, nop

// Sleeps for 200 ms.
PROGRAM nap
    mov     x0, #200
    REQUEST 3
    EXIT    0
END nap
