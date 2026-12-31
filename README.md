# MiniOS

[![CI](https://github.com/GeekyMS/MiniOS/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/GeekyMS/MiniOS/actions/workflows/ci.yml)

MiniOS is a small operating system kernel written from scratch in Rust,
with security as its organizing principle. It runs on the Raspberry Pi 3
(AArch64) and on x86-64 PCs, so far only in QEMU.

Every program is treated as hostile: it runs in user mode in its own
randomized address space, and can do only what its *tickets*
(capabilities) allow. Disk contents are parsed by an ordinary program, not
by the kernel. On the PC, devices are confined by the IOMMU and the
firmware boots only a loader signed with MiniOS's key. Every defense is
listed in [SECURITY.md](SECURITY.md) with the test that attacks it, and a
test checks that list.

![The PC booting MiniOS in QEMU and running help, ls, cat and ps in its shell](docs/media/boot.gif)

*The PC booting into the shell, typed on at its own keyboard. Recorded from
QEMU's screen by [`kernel/record-boot.py`](kernel/record-boot.py).*

## How it fits together

```mermaid
flowchart TB
    subgraph user["Programs: user mode, each in its own randomized address space"]
        shell["shell"]
        cmds["ls, cat, ps"]
        fs["fs: reads the disk's FAT32"]
    end
    subgraph kernel["Kernel"]
        tickets["Tickets: what each program may do"]
        core["Scheduler core (minios-core): no unsafe, no std"]
        mem["Memory and page tables"]
        msg["Messages between programs"]
        drivers["Drivers: disk, keyboard, screen, timer"]
    end
    subgraph hw["Hardware: Raspberry Pi 3, or a UEFI PC"]
        iommu["IOMMU (PC)"]
        disk["SD card or SATA disk"]
    end
    shell -- "requests, checked against tickets" --> tickets
    cmds --> tickets
    fs --> tickets
    tickets --> msg
    tickets --> mem
    core --- mem
    drivers --> iommu --> disk
```

Programs can do only what their tickets allow. The file system is a
program, so a malicious disk can break only that program. On the PC, the
IOMMU lets the disk reach two pages of memory and nothing else. More in
[Architecture](docs/architecture.md).

## Highlights

- **Every defense is attacked by a test.** [SECURITY.md](SECURITY.md) lists
  each attack with its defense and the tests that try it, and a test checks
  that every test named there exists.
- **Programs get only what they are handed.** Access is by tickets
  (capabilities), and disks are read by an ordinary program outside the
  kernel, so a hostile disk or program is contained.
- **Very little `unsafe`.** The scheduler core forbids it and uses no
  standard library and no outside code. In the kernel it is allowed only in
  the hardware modules, counted per file, and a test fails if a count
  grows.
- **A hardened PC.** The IOMMU confines the disk to two pages; UEFI Secure
  Boot starts only a loader signed with MiniOS's key; release builds are
  byte-for-byte reproducible, checked by CI.

## Status

All planned milestones (B0 to B9c) are complete. MiniOS is a research and
learning project, not a usable general-purpose system.

| Area | Status |
|---|---|
| Boot, interrupts, memory protection, kernel threads (Pi 3, PC) | Implemented, tested in QEMU |
| User-mode programs, tickets, message passing, read-only FAT32 file system, shell | Implemented, tested in QEMU |
| PC: UEFI loader, NX/SMEP/SMAP required, kernel kept out of programs' page tables (against Meltdown; the leak itself cannot be tried in QEMU), screen and PS/2 keyboard | Implemented, tested in QEMU |
| PC: SATA disk behind an Intel IOMMU, interrupt filtering, Secure Boot | Implemented, tested in QEMU, with gaps listed in SECURITY.md |
| Pi 4 | Boots and prints; no interrupts, threads or programs |
| Real hardware | Not yet tried |
| AMD IOMMU, loading programs from disk, file writes, networking, USB, multiple cores | Not implemented |

[PLAN.md](PLAN.md) tracks milestones and remaining work.

## Quick start

On macOS, with Rust and Homebrew:

```bash
brew install qemu   # Rust itself: the version in rust-toolchain.toml, installed by rustup

cargo kernel        # boot the Pi 3 in QEMU, into the shell
cargo pc            # boot the PC in QEMU, through the UEFI loader
cargo test --workspace
```

In the shell, try `help`, `ls card:`, `cat mem:DOCS/NOTE.TXT` and `ps`.
Ctrl-C stops a command; Ctrl-A then X leaves QEMU. The Secure Boot test
needs `kernel/secure-boot-tools.sh` run once first. See
[Getting started](docs/getting-started.md) for details, variants and
troubleshooting.

## Documentation

| | |
|---|---|
| [Getting started](docs/getting-started.md) | Build, boot both machines, run the tests |
| [Architecture](docs/architecture.md) | How the system fits together: crates, trust boundaries, boot, the path of a request, engineering rules |
| [Subsystems](docs/README.md#subsystems) | One document per part: memory, programs, tickets, IPC and files, storage, IOMMU, and more |
| [Reference](docs/README.md#reference) | Requests (system calls), build options, test suites, glossary |
| [SECURITY.md](SECURITY.md) | Trust model, every attack considered, its defense, status and tests; known gaps; how to report a vulnerability |
| [DECISIONS.md](DECISIONS.md) | Every design decision, why, and what was rejected |
| [EXPERIMENTS.md](EXPERIMENTS.md) | Test results, defenses broken on purpose to check the tests, bugs found |
| [docs/](docs/README.md) | The full map and the documentation conventions |

## Repository layout

| Path | Contents |
|---|---|
| [`kernel/`](kernel/) | The kernel, one code base for the Pi and the PC; processor and board code in `src/arch/` and `src/board/` |
| [`loader/`](loader/) | The PC's UEFI loader, which carries the kernel inside it |
| [`minios-core/`](minios-core/) | The scheduler core, shared by the kernel and the Mac version |
| [`minios-fat/`](minios-fat/) | The read-only FAT32 reader, and the disk image builders |
| [`minios-host/`](minios-host/) | The scheduler running as a macOS program, and every QEMU boot test |
| [`user/`](user/) | Programs that run on MiniOS: the runtime, file system, shell, commands and hostile test programs |
| [`docs/`](docs/) | Documentation |
| [`.github/`](.github/) | CI: the workflow and its test summary script |

## Origin

MiniOS began as a course project: a process scheduler (FIFO, Round Robin,
CFS) running as a macOS program. The same scheduler core now schedules
the kernel's threads, and the Mac version still runs
(`cargo run -p minios-host -- demo compare`). The course material is kept
in [docs/history/](docs/history/).

## How this repository was made

The code and documentation in this repository were written with an AI
coding agent. The architectural decisions were made by the project's
author, Raza; [DECISIONS.md](DECISIONS.md) records who made each one. Raza
reviewed the work throughout.

## License

No license has been chosen yet. Until one is, normal copyright applies
and no permission to reuse or redistribute the code is granted.
