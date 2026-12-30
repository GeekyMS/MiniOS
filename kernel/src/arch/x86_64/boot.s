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
