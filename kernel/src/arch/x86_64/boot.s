// First kernel code to run on a PC. Our loader (D111) enters here in 64-bit
// mode, interrupts off, with temporary page tables that map the first 4 GB
// both at its physical address and at KERNEL_BASE, and with the physical
// address of the handover in rdi.
.section .text.boot, "ax"
.global _start
_start:
    cli
    cld
    mov     r12, rdi                    // the handover, kept for Rust

    // Zero everything that is not loaded: variables, stacks and heap.
    lea     rdi, [rip + __bss_start]
    lea     rcx, [rip + __heap_end]
    sub     rcx, rdi
    shr     rcx, 3
    xor     eax, eax
    rep     stosq

    lea     rsp, [rip + __stack_end]
    xor     ebp, ebp

    // Our own segment table: the firmware's lives in memory that is now
    // free.
    lgdt    [rip + __gdt_pointer]
    push    0x08                        // kernel code
    lea     rax, [rip + 1f]
    push    rax
    retfq
1:
    mov     ax, 0x10                    // kernel data
    mov     ds, ax
    mov     es, ax
    mov     ss, ax
    xor     eax, eax
    mov     fs, ax
    mov     gs, ax

    mov     rdi, r12
    call    rust_entry
    jmp     __park

// Stops this core for good.
.global __park
__park:
    cli
2:  hlt
    jmp     2b

// The segments. Only the kernel's and the programs' kinds matter in 64-bit
// mode; the order is the one `syscall` expects (B9b). The task state is
// filled in by `descriptors.rs`. Writable: the processor marks entries.
.section .data
.balign 16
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
__gdt_pointer:
    .word   __gdt_end - __gdt - 1
    .quad   __gdt
