# MiniOS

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
brew install qemu
rustup target add aarch64-unknown-none-softfloat x86_64-unknown-none x86_64-unknown-uefi
rustup component add llvm-tools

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
