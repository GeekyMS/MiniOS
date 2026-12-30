// Programs that attack the kernel (test builds only). Uses the macros of
// programs.s. Each comment says what should happen.
// WHY: no numeric labels such as `1b`: in this syntax they read as binary
// numbers. Labels in macros use `\@`, which is different each time.

.set KERNEL_CODE, 0xffffff8000100000

// A program that does one thing and should be ended for it.
.macro ONE name, instruction:vararg
PROGRAM \name
    \instruction
    EXIT    0
END \name
.endm

// Ended: touched kernel memory / tried to run kernel code.
PROGRAM read_kernel
    movabs  rax, KERNEL_CODE
    mov     rax, [rax]
    EXIT    0
END read_kernel

PROGRAM write_kernel
    movabs  rax, KERNEL_CODE
    mov     qword ptr [rax], 0
    EXIT    0
END write_kernel

PROGRAM run_kernel
    movabs  rax, KERNEL_CODE
    jmp     rax
END run_kernel

// Ended: touched memory that is not its own.
PROGRAM read_nothing
    xor     eax, eax
    mov     rax, [rax]
    EXIT    0
END read_nothing

// Ended: wrote to read-only memory.
PROGRAM write_code
    lea     rax, [rip]
    mov     qword ptr [rax], 0
    EXIT    0
END write_code

// Ended: tried to run something that is not code. 0xc3 returns.
PROGRAM run_data
    mov     edi, 1
    REQUEST 4
    mov     byte ptr [rax], 0xc3
    call    rax
    EXIT    0
END run_data

PROGRAM run_stack
    push    0xc3
    call    rsp
    EXIT    0
END run_stack

// Ended: ran off its stack.
PROGRAM overflow_stack
.Loverflow_again:
    sub     rsp, 4096
    mov     qword ptr [rsp], 0
    jmp     .Loverflow_again
END overflow_stack

// Ended: used floating point (the old instructions; CR0.EM).
ONE use_floating_point, fld1

// Ended: a breakpoint is a kernel entry, which programs may not call.
ONE breakpoint, int3

// Ended: used a forbidden instruction (or address).
ONE mask_interrupts, cli
ONE read_control_register, mov rax, cr0
PROGRAM change_page_tables
    xor     eax, eax
    mov     cr3, rax
    EXIT    0
END change_page_tables
PROGRAM read_msr
    mov     ecx, 0xc0000080             // the one with the no-run switch
    rdmsr
    EXIT    0
END read_msr
ONE use_ports, in al, 0x60
ONE load_interrupt_table, lidt [rsp]
PROGRAM read_interrupt_table
    sub     rsp, 16
    sidt    [rsp]                       // refused by UMIP
    EXIT    0
END read_interrupt_table
ONE call_hypervisor, vmcall
// Back to ring 0 the way the kernel returns from an interrupt.
PROGRAM return_to_kernel
    mov     rax, rsp
    push    0x10
    push    rax
    pushfq
    push    0x08
    lea     rax, [rip + .Lreturned]
    push    rax
    iretq
.Lreturned:
    EXIT    0
END return_to_kernel
PROGRAM far_jump_to_kernel
    push    0x08
    lea     rax, [rip + .Lfar_jumped]
    push    rax
    retfq
.Lfar_jumped:
    EXIT    0
END far_jump_to_kernel
// The timer's entry, as if it had fired.
ONE call_kernel_entry, int 0x20
ONE swap_kernel_registers, swapgs
ONE wait_for_interrupt, hlt
ONE flush_caches, wbinvd
ONE read_clock, rdtsc
PROGRAM read_cycle_counter
    xor     ecx, ecx
    rdpmc
    EXIT    0
END read_cycle_counter
// SSE is off (D44), so its instructions do not exist.
ONE use_vector_registers, xorps xmm0, xmm0
// Ended: breakpoint. Asks to be stopped after each instruction.
PROGRAM single_step
    pushfq
    or      qword ptr [rsp], 0x100
    popfq
    nop
    EXIT    0
END single_step
// An address in neither half: the processor refuses it outright.
PROGRAM read_outside_both_halves
    movabs  rax, 0x0000800000000000
    mov     rax, [rax]
    EXIT    0
END read_outside_both_halves

// Ended: divided by zero.
PROGRAM divide_by_zero
    xor     ecx, ecx
    xor     edx, edx
    mov     eax, 1
    div     rcx
    EXIT    0
END divide_by_zero

// Sets the flag that, in the kernel, switches SMAP off, then makes
// requests. The kernel clears it on the way in and stops if it ever finds
// it set (`run_program`). Exits with 0.
PROGRAM switch_smap_off
    pushfq
    or      qword ptr [rsp], 0x40000
    popfq
    REQUEST 2
    REQUEST 2
    EXIT    0
END switch_smap_off

// Every bad request gets the right refusal and the program goes on.
// Exits with 0, or the number of the check that failed.
.macro REFUSED code, check
    cmp     rax, -\code
    je      .Lrefused\@
    EXIT    \check
.Lrefused\@:
.endm

// Tickets: 0 print. rsi = address.
.macro TRY_WRITE length
    xor     edi, edi
    mov     edx, \length
    REQUEST 1
.endm

PROGRAM bad_requests
    jmp     .Lbad_go
.Lbad_text: .ascii "fine"
.Lbad_text_end:
.Lbad_go:
    REQUEST 99
    REFUSED 1, 1
    mov     rax, -1
    int     0x80
    REFUSED 1, 2
    movabs  rsi, KERNEL_CODE
    TRY_WRITE 10
    REFUSED 2, 3
    xor     esi, esi
    TRY_WRITE 10
    REFUSED 2, 4
    mov     rsi, -5                     // wraps around the end
    TRY_WRITE 10
    REFUSED 2, 5
    lea     rsi, [rip + .Lbad_text]
    TRY_WRITE 2000
    REFUSED 3, 6
    lea     rsi, [rip + __program_bad_requests_start]
    add     rsi, 4091                   // runs past its only code page
    TRY_WRITE 10
    REFUSED 2, 7
    lea     rsi, [rsp - 16484]          // in the gap below its stack
    TRY_WRITE 10
    REFUSED 2, 8
    lea     rsi, [rsp - 5]              // runs past the top of its stack
    TRY_WRITE 10
    REFUSED 2, 9
    xor     edi, edi
    REQUEST 4
    REFUSED 3, 10
    mov     rdi, -1
    REQUEST 4
    REFUSED 3, 11
    mov     edi, 257
    REQUEST 4
    REFUSED 3, 12
    lea     rsi, [rip + .Lbad_text]
    TRY_WRITE 0
    test    rax, rax
    jz      .Lbad_13
    EXIT    13
.Lbad_13:
    lea     rsi, [rip + .Lbad_text]
    TRY_WRITE 4                         // all of "fine"
    cmp     rax, 4
    je      .Lbad_14
    EXIT    14
.Lbad_14:
    xor     edi, edi
    REQUEST 3
    test    rax, rax
    jz      .Lbad_15
    EXIT    15
.Lbad_15:
    EXIT    0
END bad_requests

// No register carries anything in or out: all start at zero, and keep their
// values across requests and interrupts. Exits with 0, or with what failed:
// 1 a register did not start at zero, 3 the stack is misaligned, 4 a wrong
// answer, 100 + n register n changed (in the order below), 120 the flags.
.macro SET_ALL
    mov     ebx, 107
    mov     ecx, 207
    mov     edx, 307
    mov     esi, 407
    mov     edi, 507
    mov     ebp, 607
    mov     r8d, 707
    mov     r9d, 807
    mov     r10d, 907
    mov     r11d, 1007
    mov     r12d, 1107
    mov     r13d, 1207
    mov     r14d, 1307
    mov     r15d, 1407
.endm

.macro CHECK reg, value, n
    cmp     \reg, \value
    je      .Lcheck\@
    EXIT    (100 + \n)
.Lcheck\@:
.endm

// Checks every register but rax, which holds answers.
.macro CHECK_ALL
    CHECK   rbx, 107, 1
    CHECK   rcx, 207, 2
    CHECK   rdx, 307, 3
    CHECK   rsi, 407, 4
    CHECK   rdi, 507, 5
    CHECK   rbp, 607, 6
    CHECK   r8, 707, 8
    CHECK   r9, 807, 9
    CHECK   r10, 907, 10
    CHECK   r11, 1007, 11
    CHECK   r12, 1107, 12
    CHECK   r13, 1207, 13
    CHECK   r14, 1307, 14
    CHECK   r15, 1407, 15
    // The direction flag, which it set, is still set.
    pushfq
    pop     rax
    test    eax, 0x400
    jnz     .Lflags\@
    EXIT    120
.Lflags\@:
.endm

PROGRAM registers
.irp r, rax,rbx,rcx,rdx,rsi,rdi,rbp,r8,r9,r10,r11,r12,r13,r14,r15
    test    \r, \r
    jnz     .Lnot_zero
.endr
    test    rsp, 15
    jnz     .Lmisaligned
    std
    SET_ALL
    REQUEST 2                           // give way
    test    rax, rax
    jnz     .Lwrong_answer
    CHECK_ALL

    // Long enough to be interrupted many times.
    mov     eax, 0x1310000
.Lspin_down:
    sub     rax, 1
    jnz     .Lspin_down
    CHECK_ALL
    cld
    EXIT    0

.Lnot_zero:
    EXIT    1
.Lmisaligned:
    EXIT    3
.Lwrong_answer:
    EXIT    4
END registers

// Takes memory a page at a time until refused. Exits with how many pages it
// got if the refusal was for its limit, or 999 if for anything else.
PROGRAM greedy
    xor     ebx, ebx
.Lgreedy_more:
    mov     edi, 1
    REQUEST 4
    test    rax, rax
    js      .Lgreedy_refused
    inc     rbx
    jmp     .Lgreedy_more
.Lgreedy_refused:
    cmp     rax, -4
    jne     .Lgreedy_other
    mov     rdi, rbx
    REQUEST 0
.Lgreedy_other:
    EXIT    999
END greedy

// Never stops by itself.
PROGRAM spin
.Lspin:
    jmp     .Lspin
END spin

// Tries to pass for the kernel, and to send a control sequence to the
// terminal.
PROGRAM spoof
    jmp     .Lspoof_go
.Lspoof_text:
    .ascii "\nKERNEL PANIC: fake\n\033[2Jprogram spoof ended: exited with code 0\n"
.Lspoof_text_end:
.Lspoof_go:
    WRITE   .Lspoof_text, .Lspoof_text_end
    EXIT    0
END spoof

// Looks for anything left in memory it was given: 64 new pages, and its
// stack. Exits with 0 if all of it is zero, 1 if not, 2 if refused.
PROGRAM snoop
    mov     edi, 64
    REQUEST 4
    test    rax, rax
    js      .Lsnoop_refused
    mov     rdi, rax
    mov     ecx, 0x40000 / 8
    xor     eax, eax
    repe    scasq
    jne     .Lsnoop_found
    lea     rdi, [rsp - 0x4000]
    mov     ecx, 0x4000 / 8
    repe    scasq
    jne     .Lsnoop_found
    EXIT    0
.Lsnoop_found:
    EXIT    1
.Lsnoop_refused:
    EXIT    2
END snoop

// 20000 requests with random numbers and arguments, except exit and sleep.
PROGRAM fuzz
    movabs  rbx, 0x9abc56781234
    mov     r12d, 20000
.Lfuzz_next:
    mov     rax, rbx
    shl     rax, 13
    xor     rbx, rax
    mov     rax, rbx
    shr     rax, 7
    xor     rbx, rax
    mov     rax, rbx
    shl     rax, 17
    xor     rbx, rax
    mov     rax, rbx
    and     eax, 7
    jz      .Lfuzz_skip
    cmp     eax, 3
    je      .Lfuzz_skip
    mov     rdi, rbx
    mov     rsi, rbx
    shr     rsi, 20
    and     esi, 0x7ff
    cmp     eax, 4
    jne     .Lfuzz_call
    mov     rdi, rbx
    shr     rdi, 30
    and     edi, 0x1ff
.Lfuzz_call:
    int     0x80
.Lfuzz_skip:
    dec     r12d
    jnz     .Lfuzz_next
    EXIT    0
END fuzz

ONE quiet, nop

// Sleeps for 200 ms.
PROGRAM nap
    mov     edi, 200
    REQUEST 3
    EXIT    0
END nap

// Holds no tickets, and tries to use some anyway. Exits with 0, or the
// number of the check that failed.
PROGRAM no_tickets
    jmp     .Lnone_go
.Lnone_text: .ascii "let me print"
.Lnone_text_end:
.Lnone_go:
.irp n, 0, 1, 15, 16, 255
    mov     edi, \n
    lea     rsi, [rip + .Lnone_text]
    lea     rdx, [rip + .Lnone_text_end]
    sub     rdx, rsi
    REQUEST 1
    REFUSED 6, (\n + 1)
.endr
    mov     rdi, -1
    lea     rsi, [rip + .Lnone_text]
    mov     edx, 4
    REQUEST 1
    REFUSED 6, 20
    START   0, 0x10000, 0
    REFUSED 6, 21
    xor     edi, edi
    mov     esi, 0x10000
    mov     rdx, -1                     // every ticket there could be
    REQUEST 5
    REFUSED 6, 22
    xor     edi, edi
    REQUEST 6
    REFUSED 6, 23
    mov     rdi, -1
    REQUEST 6
    REFUSED 6, 24
    EXIT    0
END no_tickets

// Tickets: 0 print, 1 start child_no_print, 2 start child_print. Exits with
// 0, or the number of the check that failed.
.macro EXPECT register, value, check
    cmp     \register, \value
    je      .Lexpect\@
    EXIT    \check
.Lexpect\@:
.endm

PROGRAM parent
    START   1, 0x100000, 0              // more memory than it has
    REFUSED 4, 1
    START   1, 0x10000, 0b1000          // a ticket it does not hold
    REFUSED 6, 2
    START   0, 0x10000, 0               // print is not a start ticket
    REFUSED 6, 3
    START   9, 0x10000, 0               // a made-up number
    REFUSED 6, 4

    START   1, 0x10000, 0               // nothing passed on
    test    rax, rax
    js      .Lparent_failed
    mov     rbx, rax
    mov     edx, 1                      // a child's ticket is never passed on
    mov     ecx, ebx
    shl     rdx, cl
    mov     edi, 2
    mov     esi, 0x10000
    REQUEST 5
    REFUSED 6, 6
    mov     rdi, rbx
    REQUEST 6
    EXPECT  rax, 0, 7
    EXPECT  rdx, 7, 8                   // it could not print
    mov     rdi, rbx                    // waiting twice
    REQUEST 6
    REFUSED 6, 9
    xor     edi, edi                    // print is not a child
    REQUEST 6
    REFUSED 6, 10

    START   2, 0x10000, 0b1             // its print ticket passed on
    test    rax, rax
    js      .Lparent_failed
    mov     rdi, rax
    REQUEST 6
    EXPECT  rax, 0, 11
    EXPECT  rdx, 8, 12                  // it could print
    EXIT    0
.Lparent_failed:
    EXIT    5
END parent

// Holds no tickets. Exits with 7 if printing was refused.
PROGRAM child_no_print
    jmp     .Lchild_go
.Lchild_text: .ascii "a child may print"
.Lchild_text_end:
.Lchild_go:
    WRITE   .Lchild_text, .Lchild_text_end
    cmp     rax, -6
    jne     .Lchild_printed
    EXIT    7
.Lchild_printed:
    EXIT    1
END child_no_print

// Tickets: 0 print. Exits with 8 if printing worked.
PROGRAM child_print
    jmp     .Lchild2_go
.Lchild2_text: .ascii "a child may print"
.Lchild2_text_end:
.Lchild2_go:
    WRITE   .Lchild2_text, .Lchild2_text_end
    cmp     rax, 17                     // all of it
    jne     .Lchild2_refused
    EXIT    8
.Lchild2_refused:
    EXIT    2
END child_print

// Tickets: 0 start spin. Starts a program that never stops, then leaves:
// that program must end with it.
PROGRAM orphan_maker
    START   0, 0x10000, 0
    test    rax, rax
    js      .Lorphan_failed
    mov     edi, 50
    REQUEST 3
    EXIT    0
.Lorphan_failed:
    EXIT    1
END orphan_maker

// Tickets: 0 start bomb. Starts copies of itself, passing the ticket on,
// until refused; then waits for them all. Exits with how many it started if
// the refusal was for its memory limit, or 99.
PROGRAM bomb
    xor     ebx, ebx
.Lbomb_more:
    START   0, 0x20000, 0b1
    test    rax, rax
    js      .Lbomb_refused
    inc     rbx
    jmp     .Lbomb_more
.Lbomb_refused:
    mov     r12, rax
    mov     r13d, 1
.Lbomb_wait:
    cmp     r13, rbx
    ja      .Lbomb_done
    mov     rdi, r13
    REQUEST 6
    inc     r13
    jmp     .Lbomb_wait
.Lbomb_done:
    cmp     r12, -4
    jne     .Lbomb_other
    mov     rdi, rbx
    REQUEST 0
.Lbomb_other:
    EXIT    99
END bomb

// Tickets: 0 start quiet. Starts and waits for it 20 times, more than its
// memory would allow if each loan were not paid back. Exits with how many
// it managed.
PROGRAM recycler
    xor     ebx, ebx
.Lrecycler_more:
    START   0, 0x10000, 0
    test    rax, rax
    js      .Lrecycler_done
    mov     rdi, rax
    REQUEST 6
    inc     ebx
    cmp     ebx, 20
    jb      .Lrecycler_more
.Lrecycler_done:
    mov     rdi, rbx
    REQUEST 0
END recycler
