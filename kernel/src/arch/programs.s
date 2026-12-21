// Programs, as bytes in read-only kernel memory. Each runs at its own random
// address, so it may only use addresses relative to itself.
// Requests: x8 = 0 exit(code), 1 write(address, length), 2 give way,
// 3 sleep(ms), 4 more memory(pages). The answer is in x0; a negative one
// means refused.

.macro REQUEST number
    mov     x8, #\number
    svc     #0
.endm

.macro EXIT code
    mov     x0, #\code
    REQUEST 0
.endm

// Writes the text between labels \from and \to.
.macro WRITE from, to
    adr     x0, \from
    mov     x1, #(\to - \from)
    REQUEST 1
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
