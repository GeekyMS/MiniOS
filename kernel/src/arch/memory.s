// switch_page_tables(x0: physical address of the new top table)
//
// The processor may not see two different rules for one address, so the old
// tables must be gone before the new ones appear. Meanwhile this runs at its
// physical address, which the boot tables also map in the low half.
// Uses no stack: there is none in between.
.text
.global switch_page_tables
switch_page_tables:
    dsb     sy                          // the new tables are written
    adr     x1, 1f
    ldr     x2, =KERNEL_BASE
    sub     x1, x1, x2
    adr     x2, 2f
    mrs     x3, tcr_el1
    br      x1
1:
    orr     x4, x3, #(1 << 23)          // high half off
    msr     tcr_el1, x4
    isb
    tlbi    vmalle1
    dsb     nsh
    isb
    msr     ttbr1_el1, x0
    isb
    msr     tcr_el1, x3                 // high half on, with the new rules
    isb
    br      x2
2:
    orr     x3, x3, #(1 << 7)           // low half off until B5
    msr     tcr_el1, x3
    msr     ttbr0_el1, xzr
    // WXN: the processor itself refuses to run any writable memory, even if
    // a table says otherwise.
    mrs     x4, sctlr_el1
    orr     x4, x4, #(1 << 19)
    msr     sctlr_el1, x4
    isb
    tlbi    vmalle1
    dsb     nsh
    isb
    ret
