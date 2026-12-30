// Programs, as bytes in read-only kernel memory. Each runs at its own random
// address, so it may only use addresses relative to itself.
// Requests (D120): `int 0x80` with the number in rax: 0 exit(code), 1
// write(ticket, address, length), 2 give way, 3 sleep(ms), 4 more
// memory(pages), 5 start(ticket, limit, tickets to give), 6 wait(ticket).
// Arguments in rdi, rsi, rdx, rcx, r8. The answer is in rax (and rdx for
// wait); a negative one means refused.

.macro REQUEST number
    mov     eax, \number
    int     0x80
.endm

.macro EXIT code
    mov     edi, \code
    REQUEST 0
.endm

// Writes the text between labels \from and \to, with print ticket 0.
// WHY: lengths are worked out at run time. In this syntax a difference of
// two labels reads as a memory address.
.macro WRITE from, to
    xor     edi, edi
    lea     rsi, [rip + \from]
    lea     rdx, [rip + \to]
    sub     rdx, rsi
    REQUEST 1
.endm

// Starts the program of start ticket \ticket with \limit bytes, giving it
// the tickets in the mask \give.
.macro START ticket, limit, give
    mov     edi, \ticket
    mov     esi, \limit
    mov     edx, \give
    REQUEST 5
.endm

.macro PROGRAM name
    .section .rodata.program.\name, "a"
    .balign 4
    .global __program_\name\()_start
    __program_\name\()_start:
.endm

.macro END name
    .global __program_\name\()_end
    __program_\name\()_end:
.endm

PROGRAM hello
    jmp     .Lhello_go
.Lhello_1: .ascii "hello from a program"
.Lhello_2: .ascii "it got 8 KB more memory and used it"
.Lhello_3:
.Lhello_go:
    WRITE   .Lhello_1, .Lhello_2
    mov     edi, 2
    REQUEST 4
    test    rax, rax
    js      .Lhello_refused
    mov     byte ptr [rax], 0x4d
    mov     byte ptr [rax + 4096], 0x4d
    WRITE   .Lhello_2, .Lhello_3
    EXIT    0
.Lhello_refused:
    EXIT    1
END hello

// Tries to read the kernel's code.
PROGRAM intruder
    movabs  rax, 0xffffff8000100000
    mov     rax, [rax]
    EXIT    0
END intruder

// Tickets: 0 print, 1 start hello, 2 start intruder. Starts hello with its
// print ticket, then intruder with nothing, and checks how each ended.
PROGRAM launcher
    jmp     .Llauncher_go
.Llauncher_1: .ascii "the intruder I started was stopped, as it should be"
.Llauncher_2: .ascii "something went wrong"
.Llauncher_3:
.Llauncher_go:
    START   1, 0x10000, 0b1
    test    rax, rax
    js      .Llauncher_wrong
    mov     rdi, rax
    REQUEST 6
    test    rax, rax
    jnz     .Llauncher_wrong
    START   2, 0x10000, 0
    test    rax, rax
    js      .Llauncher_wrong
    mov     rdi, rax
    REQUEST 6
    cmp     rax, 1                      // failed
    jne     .Llauncher_wrong
    WRITE   .Llauncher_1, .Llauncher_2
    EXIT    0
.Llauncher_wrong:
    WRITE   .Llauncher_2, .Llauncher_3
    EXIT    1
END launcher
