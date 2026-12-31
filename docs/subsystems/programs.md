# Programs

## Purpose

A program is code the kernel does not trust, running in user mode (EL0 on
the Pi, ring 3 on the PC) in an address space of its own. This subsystem
loads programs, runs them, serves their requests, and ends them. Its
starting assumption is that every program is malicious (D36).

## Source

| File | Contents |
|---|---|
| [`kernel/src/programs.rs`](../../kernel/src/programs.rs) | Built-in program list, starting, the run loop, serving requests, ending and clean-up |
| [`kernel/src/requests.rs`](../../kernel/src/requests.rs) | Decoding requests and their limits; refusal numbers |
| [`kernel/src/elf.rs`](../../kernel/src/elf.rs) | The strict ELF loader (pure; tested on the Mac) |
| [`kernel/src/allowance.rs`](../../kernel/src/allowance.rs) | The printing allowance |
| `kernel/src/arch/*/user.s`, `kernel/src/arch/*/mod.rs` | Entering and leaving user mode; why a program stopped |
| `kernel/src/arch/*/programs.s` | Small assembly programs built into the kernel (`hello`, `intruder`, `launcher`, hostile ones) |
| [`user/runtime/`](../../user/runtime/) | What every Rust program is built on: entry point, request wrappers, panic handler |
| [`user/`](../../user/) | The programs themselves |

## Design

### Where programs come from

All programs are built into the kernel (D96, D129). The kernel's
`build.rs` compiles the `user/` workspace for the kernel's target and
embeds each executable; small assembly programs are embedded as raw bytes.
`programs::all()` lists them, and a program is named by its index in that
list, which is what a Start ticket holds (D78). Hostile test programs are
in the list only in test builds.

| Program | Role |
|---|---|
| `fs` | The file system, one copy per disk (D89) |
| `shell`, `ls`, `cat`, `ps`, `echo` | The shell and its commands |
| `hello`, `intruder`, `launcher` | Boot demo: `launcher` starts `hello` with a Print ticket, and `intruder`, which tries to read kernel memory and is ended |
| `librarian`, `reader` | Files demo (tests) |
| `user/attacks/*`, `writable_code`, assembly programs | Hostile test programs (test builds only) |

### Loading

Rust programs are ELF files, checked by `elf::Image::check` before any
memory is touched. It accepts only a 64-bit little-endian file for this
processor, position-independent, with page-aligned parts that follow each
other without gaps, none both writable and executable, needing no
libraries and only the simplest relocation (D85). Anything else is
refused, so a hostile file can only fail. The loader is pure arithmetic and
is tested on the Mac with an attack per rule and 50,000 randomly damaged
files.

`space::Space::new` then builds the address space at random places (see
[Memory](memory.md)), and the program starts with every register zero
except its entry point, stack pointer and address space.

### Running

```mermaid
flowchart TB
    S["Program::run (on its kernel thread)"] --> R["arch::run_program:<br/>enter user mode"]
    R -- "interrupted (tick, input)" --> CHK{"must end?"}
    CHK -- no --> R
    CHK -- yes --> END
    R -- "request" --> D["requests::decode"] --> SV["Program::serve<br/>(check ticket, copy through the window)"] --> A["answer in registers"] --> CHK
    R -- "fault" --> END["end: record outcome,<br/>stop its children, wait for them,<br/>free its memory and tickets"]
    D -- "Exit" --> END
```

Each program has one kernel thread. It enters user mode, and returns to
the kernel on an interrupt, a request or a fault. Requests are served on
that same thread, so a program waiting in `Call` or `ReadKeys` holds only
its own thread. The request interface is in [Requests](../reference/requests.md).

### Starting other programs

A program starts another with `Start` or `StartWith`, naming a Start
ticket, a memory limit and which of its own tickets to pass on
([Tickets](tickets.md)). The memory limit is lent out of the starter's own
limit and returned when the starter collects the outcome with `Wait` or
`Check`, so a chain of programs can never hold more than the first one was
given (D69, D79).

### Ending

A program ends when it exits, faults, is stopped by its starter (`Stop`,
D98), or its starter ends (D76). Then:

1. Everything it started is marked to end, and woken if it was waiting.
   They end at their next turn (`its starter ended`).
2. It waits for them before freeing its own memory.
3. Talking points it served are closed; callers waiting on them are
   refused with `NoServer` (D86).
4. Its outcome is recorded for its starter: exited with a code, failed, or
   stopped.

Every ending is printed: `program NAME ended: WHY`. Development builds add
where it happened; release builds do not (D52).

### Output

Programs print through `Write`, with a Print ticket. Each line is tagged
`[name]`, and bytes other than printable ASCII become `?`, so a program
cannot pass for the kernel or another program, or send terminal control
sequences. The printing allowance lets a program print 8 KB at once, then
4 KB per second; past that its `Write` waits. Nothing is dropped, and other
programs keep printing (D107).

## Invariants

- A program's registers, memory and tickets are reachable only through
  its own kernel thread and the window.
- A program never outlives its starter.
- A program's memory and tickets are freed exactly once, after its
  children have ended.

## Failure modes

| Failure | Result |
|---|---|
| Bad request (unknown number, bad argument, missing ticket) | Refused with a negative number; the program goes on (D67) |
| Touching memory it does not own, forbidden instruction, floating point | The program is ended with the reason |
| Out of memory, threads or address-space numbers at start | `Start` refused (`NoMemory`, `OverLimit`); the starter goes on |
| A program that never ends | Its starter can `Stop` it; it ends when its starter does |
| A program that prints without end | Slowed to its allowance |

## Security

The B5a (programs), B5b, B8 (hardening) and B9b (programs on the PC)
sections of [SECURITY.md](../../SECURITY.md); attacks B-1 to B-5 (programs
on the kernel), C1, C4, C5 and D-1.

## Tests

`hostile_programs_are_ended_and_the_kernel_carries_on` and its PC version
run the hostile programs; `elf` tests on the Mac
(`random_damage_never_gets_past_the_rules` and others); `requests` decoding
tests; `programs_and_the_disk_reader_forbid_unsafe`.

## Limitations

- Programs cannot be loaded from a disk; signed programs are planned (D35,
  D-4 in SECURITY.md).
- One kernel thread per program, so at most 256 threads in all, programs
  included.
- Only the simplest relocation type is supported, by design.

## Decisions

D36, D66 to D79, D85, D88, D96, D98, D101, D106, D107, D120, D129.
