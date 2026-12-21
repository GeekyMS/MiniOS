// Programs, as bytes in read-only kernel memory. Each runs at its own random
// address, so it may only use addresses relative to itself.
// Requests: x8 = 0 exit(code), 1 write(ticket, address, length), 2 give
// way, 3 sleep(ms), 4 more memory(pages), 5 start(ticket, limit, tickets to
// give), 6 wait(ticket). The answer is in x0 (and x1 for wait); a negative
// one means refused.

.macro REQUEST number
    mov     x8, #\number
    svc     #0
.endm

.macro EXIT code
    mov     x0, #\code
    REQUEST 0
.endm

// Writes the text between labels \from and \to, with print ticket 0.
.macro WRITE from, to
    mov     x0, #0
    adr     x1, \from
    mov     x2, #(\to - \from)
    REQUEST 1
.endm

// Starts the program of start ticket \ticket with \limit bytes, giving it
// the tickets in the mask \give.
.macro START ticket, limit, give
    mov     x0, #\ticket
    mov     x1, #\limit
    mov     x2, #\give
    REQUEST 5
.endm

.macro PROGRAM name
    .section .rodata.program.\name, "a"
    .balign 4
    .global __program_\name\()_start
    __program_\name\()_start:
.endm

.macro END name
    .balign 4
    .global __program_\name\()_end
    __program_\name\()_end:
.endm

PROGRAM hello
    b       1f
.Lhello_1: .ascii "hello from a program"
.Lhello_2: .ascii "it got 8 KB more memory and used it"
.Lhello_3:
    .balign 4
1:  WRITE   .Lhello_1, .Lhello_2
    mov     x0, #2
    REQUEST 4
    tbnz    x0, #63, 2f
    mov     x9, #0x4d
    strb    w9, [x0]
    add     x0, x0, #4096
    strb    w9, [x0]
    WRITE   .Lhello_2, .Lhello_3
    EXIT    0
2:  EXIT    1
END hello

// Tries to read the kernel's code.
PROGRAM intruder
    movz    x0, #0x0008, lsl #16
    movk    x0, #0xff80, lsl #32
    movk    x0, #0xffff, lsl #48
    ldr     x1, [x0]
    EXIT    0
END intruder

// Tickets: 0 print, 1 start hello, 2 start intruder. Starts hello with its
// print ticket, then intruder with nothing, and checks how each ended.
PROGRAM launcher
    b       1f
.Llauncher_1: .ascii "the intruder I started was stopped, as it should be"
.Llauncher_2: .ascii "something went wrong"
.Llauncher_3:
    .balign 4
1:  START   1, 0x10000, 0b1
    tbnz    x0, #63, 3f
    REQUEST 6
    cbnz    x0, 3f
    START   2, 0x10000, 0
    tbnz    x0, #63, 3f
    REQUEST 6
    cmp     x0, #1                      // failed
    b.ne    3f
    WRITE   .Llauncher_1, .Llauncher_2
    EXIT    0
3:  WRITE   .Llauncher_2, .Llauncher_3
    EXIT    1
END launcher
