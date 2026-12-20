# MiniOS plan: a security-focused OS on the Raspberry Pi

**Status: confirmed by Raza on 2026-12-19 (D40).** Target: finished by
2027-01-09, not a hard deadline. **B0, B1 and B2 are done** (2026-12-19). Next: B3.

Part 1 (userspace MiniOS: process management, FIFO, Round Robin, CFS, real
child processes) is complete.

| # | Milestone | Done when | Security work (see `SECURITY.md`) |
|---|---|---|---|
| **B0** | Workspace split: `minios-core`, `minios-host`, `kernel` (D29) | Host tests pass unchanged; core builds for bare metal | Forbid `unsafe` in the core; overflow checks in release; review panics in the core |
| **B1** | Bare metal: boot, EL2 to EL1, serial output, panic handler, board module | QEMU prints "hello from MiniOS" | Rules for `unsafe`; other cores parked |
| **B2** | Interrupts: exception vectors, crash dumps, timer, serial input | A tick prints; typed keys echo back | CPU- and board-specific code kept separate (D37); every exception handled; crash dumps never reach programs |
| **B3** | Memory: page allocator, kernel heap, MMU | `Vec`/`BTreeMap` work in the kernel | W^X, guard pages, zeroed pages; GPU and DMA registers mapped for the kernel only (D38) |
| **B4** | Kernel threads on the existing schedulers, preemption, locks | Threads interleave under CFS | Thread limits; no panic paths in the scheduler |
| **B5** | User mode, per-process page tables, syscalls, process creation | A crashing program does not take down the kernel | The main security boundary: capabilities (D32), `spawn` (D34), safe user-memory access, syscall fuzzing |
| **B6** | File system: RAM disk, VFS, then SD card with read-only FAT32 | `open`/`read` work from programs | File system runs outside the kernel (D33); file capabilities; parser fuzzing |
| **B7** | Programs and shell: ELF loader, `ls`, `cat`, `ps` | Commands can be typed into MiniOS on the Pi | Strict loader; shell grants permissions explicitly |
| **B8** | Attack and harden | The attack suite runs and every result is recorded | Try to break every defense; fix or record what gets through |
| **B9** | Port to an x86-64 PC (D37, D39), in QEMU first | The same programs and attack suite run there | IOMMU, the CPU protections the Pi lacks, Secure Boot |

**Stretch goals after B7:** address randomization (if not done in B5),
signed programs, signed boot, encrypted storage, multicore, signals, pipes,
blocking I/O, SD card writes, HDMI output.

**Alongside:** kernel tests run headless in QEMU. Once the board is
available, demos also run on the Pi.
