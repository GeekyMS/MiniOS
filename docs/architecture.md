# Architecture

MiniOS is a small kernel written from scratch in Rust, for the Raspberry
Pi 3 (AArch64) and x86-64 PCs. This document describes how its parts fit
together: the crates, the trust boundaries, how the machine starts, and how
a program's request travels through the kernel. Each part is covered in
depth by its own [subsystem document](README.md#subsystems).

## Design goals

MiniOS is built for security first (D31). Three choices follow from that
and shape the whole system:

1. **Programs are hostile.** Every program runs in user mode (EL0 on the
   Pi, ring 3 on the PC) in its own address space, and every value it
   passes the kernel is checked. A bad request is refused with an error;
   touching memory it does not own ends the program (D67).
2. **Nothing is reachable by default.** A program can do only what its
   *tickets* (capabilities) allow, and it gets tickets only from the
   program that starts it (D32, D66, D74). There is no global namespace, no
   user identity, and no way to ask for a permission.
3. **Risky parsing runs outside the kernel.** The file system, which parses
   disk contents, is an ordinary program (D33). A booby-trapped disk can
   crash that program, not the kernel.

And one choice about how the code is built: **a defense counts only once a
test has attacked it** (D104). [SECURITY.md](../SECURITY.md) lists every
defense with the test that attacks it, and a test checks that those tests
exist.

## Crates

```mermaid
flowchart TB
    subgraph host["Runs on the Mac (std)"]
        HOST["minios-host<br/>Mac drivers for the core,<br/>all QEMU boot tests"]
    end
    subgraph shared["no_std, no unsafe"]
        CORE["minios-core<br/>process table, schedulers"]
        FAT["minios-fat<br/>FAT32 reader<br/>(+ image builder, std, feature make)"]
    end
    subgraph machine["Runs on the Pi or the PC"]
        KERNEL["kernel<br/>one code base for both machines"]
        LOADER["loader<br/>PC UEFI loader,<br/>carries the kernel"]
        USER["user/ (own workspace)<br/>runtime, fs, shell, commands,<br/>hostile test programs"]
    end
    HOST --> CORE
    KERNEL --> CORE
    USER -- "fs program" --> FAT
    KERNEL -. "build.rs builds and embeds" .-> USER
    KERNEL -. "build.rs builds the memory disk with" .-> FAT
    LOADER -. "embeds" .-> KERNEL
    HOST -. "boots in QEMU" .-> KERNEL
```

| Crate | Role | Constraints |
|---|---|---|
| [`minios-core`](../minios-core/) | The scheduler core: process table, FIFO, Round Robin and CFS, the `Executor` interface | `no_std`, no `unsafe`, no clock reads, threads, I/O, floating point, third-party code, or panics outside tests (D29, D41, D43, D44) |
| [`minios-host`](../minios-host/) | Drives the core on macOS (simulated and real processes), and holds every QEMU boot test | Uses `std`; the only crate with third-party dependencies (`nix` for signals, D18, and `ctrlc`) |
| [`minios-fat`](../minios-fat/) | Read-only FAT32 reader, used by the file system program; with the `make` feature, the disk image builder used by the build and the tests | The reader is `no_std` and forbids `unsafe` |
| [`kernel`](../kernel/) | The kernel, for the Pi and the PC. Built for the Mac too, where its pure modules' unit tests run | `unsafe` only in `arch/` and `board/` (D47) |
| [`loader`](../loader/) | The PC's UEFI loader. Carries the kernel inside it, so one Secure Boot signature covers both (D116) | `unsafe` only in `firmware.rs` |
| [`user/`](../user/) | Programs that run on MiniOS. A separate Cargo workspace, built by the kernel's `build.rs` and embedded in the kernel (D96) | `unsafe` only in `runtime` (D88) |

The kernel and loader are left out of the workspace's default members, so
plain `cargo build` and `cargo test` work on the Mac;
`cargo test --workspace` includes them.

## Trust model

Programs, disk contents, devices that can copy memory, firmware tables and
typed input are all treated as hostile. The firmware, the hardware, and
the kernel, core and loader themselves are trusted. The full table, with
the boundary that contains each untrusted component, is in
[SECURITY.md](../SECURITY.md#trust-model).

## Privilege and address spaces

```mermaid
flowchart LR
    subgraph EL0["User mode (EL0 / ring 3)"]
        P1["program<br/>own page tables"]
        P2["program<br/>own page tables"]
        FS["file system program"]
        SH["shell"]
    end
    subgraph EL1["Kernel mode (EL1 / ring 0)"]
        K["kernel<br/>at 0xffff_ff80_0000_0000"]
    end
    P1 -- "request<br/>svc #0 / int 0x80" --> K
    SH -- request --> K
    FS -- request --> K
    K -- "message copy" --> FS
```

- The kernel lives at the top of the address space
  (`paging::KERNEL_BASE` = `0xffff_ff80_0000_0000`, D56). Programs live in
  the lower half, below `PROGRAM_END` (512 GB).
- Each program has its own page tables. Its code, its 16 KB stack and its
  extra memory each sit in a different, randomly chosen gigabyte (D70).
- Programs never share memory. Messages between them are copied by the
  kernel (D80).
- The kernel does not keep program memory mapped. It opens one page of
  one program at a time through *the window*, copies, and closes it (D68).
  This is a software stand-in for PAN (Privileged Access Never), which the
  Pi's processor lacks. On the PC, SMAP is also on (D115).
- On the PC, while a program runs, its page tables hold nothing of the
  kernel but *the door*: the entry and exit code and the few processor
  tables it needs (D121). This keeps Meltdown-style reads from reaching
  kernel memory. On the Pi, the kernel's addresses are in a separate
  page-table root (`TTBR1`), mapped for EL1 only; the Pi 3's Cortex-A53 is
  reported not to be affected by Meltdown (E1).

See [Memory](subsystems/memory.md).

## How the machine starts

```mermaid
flowchart TB
    subgraph Pi["Raspberry Pi 3"]
        G["GPU firmware loads<br/>the raw kernel image"] --> A["boot code: core 0 only,<br/>EL2 → EL1, FP off"]
    end
    subgraph PC["x86-64 PC"]
        U["UEFI firmware<br/>(Secure Boot checks signature)"] --> L["loader: checks the embedded kernel,<br/>places it at 1 MB,<br/>hands over memory map, screen, ACPI"]
        L --> X["kernel checks the handover,<br/>refuses a CPU without NX, SMEP, SMAP, RDRAND"]
    end
    A --> M["memory: frames, heap, page tables on,<br/>rules audited"]
    X --> M
    M --> T["threads, interrupts, 10 ms tick"]
    T --> D["demo thread: first programs,<br/>a file system per disk,<br/>the shell (kept running by the keeper)"]
```

The kernel continues only on core 0, at the expected privilege level, on
the processor it was built for; anything else stops it (D50). On the PC,
the disk is turned on only behind the IOMMU; without one, the disk stays
off and the kernel says why (D114). See [Boot](subsystems/boot.md).

## The life of a request

A program asks the kernel for something with a *request* (a system call).
`Call`, which sends a message to another program, shows most of the path:

```mermaid
sequenceDiagram
    participant C as caller (EL0)
    participant CT as caller's kernel thread
    participant T as talking point
    participant ST as server's kernel thread
    participant S as server (EL0)
    C->>CT: svc #0 / int 0x80 (number 7, ticket, buffer, length, room, timeout)
    CT->>CT: decode and check arguments (requests::decode)
    CT->>CT: ticket must be a Talk ticket (tickets::get)
    CT->>CT: check the answer buffer is writable, copy the message in
    CT->>T: queue the message, stamped with the ticket's badge
    S->>ST: Receive (number 8)
    ST->>T: take the message
    ST->>S: copy it into the server's memory, answer badge
    S->>ST: Reply (number 9)
    ST->>T: post the answer
    T-->>CT: wake the caller
    CT->>C: copy the answer in, return its length
```

Every program has a kernel thread of its own that runs it and serves its
requests (`programs::Program::run`). A request:

1. Arrives as an exception from user mode. The number and up to five
   arguments are read from registers. See
   [Requests](reference/requests.md) for the registers on each machine.
2. Is decoded by `requests::decode`, which refuses unknown numbers and
   oversized lengths before anything else runs.
3. Names its ticket by number. The kernel looks it up in the program's own
   list. A missing ticket or one of the wrong kind is refused
   (`NoTicket`).
4. Touches program memory only through `space` (the window), which refuses
   any address outside the program's own pages.
5. Answers with a value, or a negative refusal number (D67).

A fault in user mode (a bad address, a forbidden instruction) ends the
program with a reason (`program NAME ended: ...`). A fault in the kernel
stops the machine (D48).

## Scheduling

There is one scheduler: the core's CFS, the same code that runs on the Mac
(D61). The kernel is one more implementation of the core's `Executor`
interface, so every scheduling decision is made by `minios-core`, and the
kernel carries it out by switching stacks. Every program is a kernel
thread, so programs and kernel threads share one run queue. See
[Threads](subsystems/threads.md) and
[Scheduler core](subsystems/scheduler-core.md).

## Source layout

| Path | Contents |
|---|---|
| `kernel/src/arch/aarch64/`, `kernel/src/arch/x86_64/` | Processor-specific code: entry, exceptions, timer, page-table switching |
| `kernel/src/arch/memory.rs`, `arch/lock.rs` | Shared by both processors, using the few instructions each provides |
| `kernel/src/board/pi/`, `kernel/src/board/pc/` | Board-specific code: device addresses and drivers' register access |
| `kernel/src/*.rs` | Everything else, shared by both machines, without `unsafe` |
| `kernel/kernel.ld`, `kernel/pc.ld` | Linker scripts (Pi, PC) |
| `kernel/build.rs` | Builds `user/` and the memory disk, embeds both |
| `kernel/run-qemu.sh`, `kernel/run-pc.sh` | Runners behind `cargo kernel` and `cargo pc` |

Many kernel modules are pure arithmetic over inputs (`paging`, `layout`,
`elf`, `partition`, `heap`, `frames`, `acpi`, `vtd_format`, `keys`,
`font`). They are built and unit-tested on the Mac, and `arch` turns their
results into hardware state. `kernel/src/main.rs` shows which modules each
machine builds.

## Engineering rules

These are enforced by tests or by the compiler where possible. There is
no CI: the tests are run locally before each commit.

| Rule | Enforced by |
|---|---|
| `unsafe` only in `kernel/src/arch/`, `kernel/src/board/`, `loader/src/firmware.rs` and `user/runtime/` (D47, D59, D88); every `unsafe` block has a `SAFETY:` comment | `#![deny(unsafe_code)]` and `#[forbid(unsafe_code)]` per module; `only_the_hardware_modules_may_use_unsafe`, `no_new_unsafe_has_crept_in` (which counts each file's uses); clippy's `undocumented_unsafe_blocks` in `kernel` and `loader`, when clippy is run |
| `minios-core`: no `std`, clock, threads, I/O, `unsafe`, floating point, third-party code; no `unwrap`, `expect` or `panic!` outside tests (D29, D41, D43, D44) | `no_std`, `forbid(unsafe_code)`, review |
| No third-party code in the core or the kernel (D43) | `kernel/Cargo.toml` depends only on `minios-core` and `minios-fat` |
| No floating point in the kernel (D44) | Soft-float target on the Pi; FP switched off in the processor |
| Integer overflow never wraps silently, in any build (A8) | `overflow-checks = true` in every release profile |
| Test-only code cannot reach a release kernel (D49) | A release build with any test feature refuses to compile; tested by `a_release_kernel_with_test_features_does_not_compile` |
| The core and kernel always build for the Pi | `cargo build -p minios-core -p kernel --target aarch64-unknown-none-softfloat` |
| Every defense marked tested names a test that exists (D104) | `every_tested_defense_names_tests_that_exist` |

Comments marked `// WHY:` explain a choice that is not obvious from the
code; `// SAFETY:` justifies an `unsafe` block.

## Limitations

The project's current maturity, stated plainly:

- Everything runs in QEMU. Nothing has run on a real Pi or PC yet.
- One processor core. The other cores are parked.
- Disks are read-only. Programs are built into the kernel; none can be
  loaded from a disk (D96, D129).
- No networking, no USB, no signals or pipes, no file writes.
- The Pi 4 boots and prints, but has no interrupts, threads or programs
  (D54).
- On the PC, only Intel's IOMMU is supported (D127).

Work not yet done is tracked in [PLAN.md](../PLAN.md); defenses not yet
built are listed as gaps in [SECURITY.md](../SECURITY.md).
