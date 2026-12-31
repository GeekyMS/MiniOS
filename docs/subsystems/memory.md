# Memory

## Purpose

Memory management hands out physical memory, builds the page tables the
processor enforces, and gives each program an address space of its own
that the kernel itself only reaches deliberately. The rules are the same
on both processors; only how a table entry is encoded differs.

## Source

| File | Contents |
|---|---|
| [`kernel/src/frames.rs`](../../kernel/src/frames.rs) | Physical frames (4 KB): one state byte each |
| [`kernel/src/heap.rs`](../../kernel/src/heap.rs) | The kernel heap's bookkeeping, in 32-byte units, kept apart from the heap |
| [`kernel/src/paging.rs`](../../kernel/src/paging.rs) | Page-table rules and audits, for both processors (`Arm`, `X86` formats) |
| [`kernel/src/arch/memory.rs`](../../kernel/src/arch/memory.rs) | Turns those decisions into real memory: mapping, the window, stacks, the global allocator |
| [`kernel/src/space.rs`](../../kernel/src/space.rs) | A program's address space: its tables, pages, limit and audit |
| [`kernel/src/layout.rs`](../../kernel/src/layout.rs) | Where a program's parts go (random placement, pure arithmetic) |

`frames`, `heap`, `paging` and `layout` do no I/O and are unit-tested on
the Mac; `arch::memory` applies their results.

## Design

### Physical memory

MiniOS uses the first 512 MB of RAM on both machines (D60, D118).

```
0 MB                    32 MB                                    512 MB
├── kernel image ── kernel frames, heap ──┼──────── program frames ────────┤
     (≤ 4 MB Pi, ≤ 8 MB PC)                 only reached through the window
```

| Region | Size | Notes |
|---|---|---|
| Kernel image | up to 4 MB (Pi) / 8 MB (PC) | Linker-script limit (`IMAGE_LIMIT`) |
| Kernel memory | the rest of the first 32 MB: 28 MB on the Pi, 23 MB in QEMU's PC (5 MB under its Secure Boot firmware) | Page tables, thread stacks, kernel frames |
| Kernel heap | 1 MB | Reserved inside the kernel image by the linker script |
| Program memory | 480 MB | Above `PROGRAM_MEMORY` (32 MB) |

On the PC, which memory is free comes from the loader's handover, checked
first (see [Boot](boot.md)).

Frames are tracked in a fixed array, one byte per frame: reserved, free
(possibly holding old data), free and wiped, or used. Reserved is 0, so a
frame nobody declared usable is never handed out. A `Frame` value cannot be
copied: whoever holds one is its only owner. Frames are wiped when freed
and before first use (D58).

The heap keeps one byte per 32-byte unit in an array away from the heap
memory itself, so writing past the end of an allocation cannot corrupt the
records. Freeing something that is not an allocation of that size stops
the kernel. Out of memory refuses the request instead of crashing (D57).

### The kernel's address space

The kernel runs at `0xffff_ff80_0000_0000` (`KERNEL_BASE`, D56). Its own
tables map:

- its code read-only and executable, constants read-only, data and stacks
  writable and never executable (W^X);
- kernel memory, writable and never executable;
- only the device pages the drivers use (D60);
- thread stacks in their own region, each with an unmapped guard below
  (see [Threads](threads.md));
- the window (below), unmapped except during a copy.

Program memory is not mapped for the kernel. The kernel's page rules are
audited at every boot (`arch::memory::audit`).

### A program's address space

```mermaid
flowchart TB
    subgraph prog["Program's lower half (below 512 GB), 1 GB slots"]
        S0["slot 0: never used<br/>(null and small addresses fault)"]
        C["code: one random slot, random page"]
        ST["stack: 16 KB, unmapped page below,<br/>another random slot"]
        X["extra memory: up to 512 MB,<br/>grows upwards, a third slot"]
    end
    subgraph upper["Upper half"]
        D["PC only: the door, kernel-only"]
    end
```

- Each part lands in a different randomly chosen gigabyte, at a random
  page: about 27 bits of randomness each, from the hardware random number
  generator. If randomness is unavailable, the program is refused rather
  than placed predictably (D70, D72).
- Code is read-only and executable by the program only; data is never
  executable; nothing is executable by the kernel (PXN on the Pi, SMEP on
  the PC).
- Everything a program costs counts against its memory limit, its page
  tables included (D69).
- On the Pi, each program has one of 255 address-space numbers (ASIDs),
  so switching programs does not flush the address cache. The PC does not
  use PCIDs: every switch flushes it.

### The window

The kernel reaches program memory only through *the window*: one page of
the kernel's address space, mapped to one program frame for one copy and
unmapped again, with interrupts paused (D68). A kernel bug can therefore
reach at most the page being copied, not every program's memory; this
also defeats attacks that rely on all memory being mapped in the kernel
(ret2dir). It stands in for PAN, which the Pi's processor lacks; on the
PC, SMAP is on as well (D115).

All copies go through `Space::read`, `Space::write` and their `check_*`
versions, which refuse any address outside the program's own pages
(`BadAddress`) before anything is copied.

### The door (PC)

On the PC, a program's top-level table holds two entries: its own memory,
and the door: the kernel-only mapping of the code that enters and leaves
the kernel and the processor tables it needs (GDT, IDT, TSS). Each request
or interrupt switches to the kernel's full tables and back (D121). The rest
of the kernel is absent while the program runs, so Meltdown-style reads
find nothing to read. Global pages are not used, so nothing of the kernel
stays in the address cache across a switch.

On the Pi, the kernel is in the separate `TTBR1` table, mapped for EL1
only.

## Invariants

| Invariant | Enforced by |
|---|---|
| No page is both writable and executable | `paging` rules; kernel audit at boot; program audit |
| Kernel memory never appears in a program's tables | `Space::audit`: every page is exactly the frame recorded for that address, with its part's rules, and nothing else is present but the door (D125). Runs when a program starts and after every `Grow` |
| The kernel never executes or touches program memory directly | PXN / SMEP; the window; SMAP on the PC |
| A program never holds more than its limit | Counted in `Space`, page tables included |
| Freed memory never leaks old data | Wiped on free and before first use |

## Failure modes

| Failure | Result |
|---|---|
| Out of frames or heap | The request is refused (`NoMemory`); the kernel carries on (D57) |
| A program touches memory it does not own | It is ended: `touched kernel memory`, `ran off its stack`, etc. (D67) |
| A kernel page-rule audit fails at boot | Panic with the reason |
| Freeing a non-allocation | The kernel stops (a bug) |

## Security

Attacks A2 (code injection), A3 (kernel running user memory), A4 (stack
overflow), A6 (guessing addresses), A7 (leftover data), C1 (reading another
program's memory), and the B3, B5a and B9b sections of
[SECURITY.md](../../SECURITY.md).

## Tests

- Mac: `paging` tests for both formats, including
  `the_program_audit_catches_every_broken_table_on_a_pc` and
  `program_pages_on_a_pc_are_never_writable_and_runnable`; `heap`, `frames`
  and `layout` tests.
- QEMU: `the_kernel_cannot_change_its_code_or_run_its_data`,
  `memory_the_kernel_does_not_need_is_out_of_reach`,
  `kernel_memory_is_wiped_refused_and_big_enough`,
  `the_kernel_cannot_see_program_memory`, the hostile programs suite, and
  their PC versions.

## Limitations

- At most 512 MB of RAM is used, on both machines.
- No PCID on the PC: a speed cost, not measured.
- The window costs a map, a copy and an unmap per page; not measured on
  real hardware (D68 says to revisit with measurements).
- No shared memory between programs, by design (D80).

## Decisions

D56 to D60, D66 to D70, D72, D115, D121, D125.
