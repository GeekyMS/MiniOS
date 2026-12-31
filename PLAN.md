# MiniOS plan: a security-focused OS on the Raspberry Pi

**Status: confirmed by Raza on 2026-12-19 (D40).** Target: finished by
2027-01-09, not a hard deadline. **B0 to B4 are done** (2026-12-20). **B5a is done** (2026-12-20). **B5b is done** (2026-12-20). **B6 is done** (2026-12-21: B6a files, B6b the SD card). **B7 is done** (2026-12-22: the shell, D94 to D100). **B8 is done** (2026-12-28: attack and harden, D101 to D109). **B9a is done** (2026-12-28: the kernel starts on a PC through its own UEFI loader, D110 to D118). **B9b is done** (2026-12-29: programs, screen and keyboard on the PC, D119 to D123). **B9c is done** (2026-12-30: the PC's disk behind its IOMMU, and Secure Boot, D126 to D133). Next: not yet decided (open: the delivery to-dos from the audit).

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

**Stretch goals after B7:** address randomization (done in B5),
signed programs, signed boot (done on the PC in B9c), encrypted storage,
multicore, signals, pipes, blocking I/O, SD card writes, HDMI output.

**To do later (Raza):**
- More fonts for the screen, besides MiniOS's own letters (D119).
- Close the DMA window before the kernel turns the IOMMU on, while the
  firmware and loader run (D131).
- AMD's IOMMU (D127).
- Check by hand the two commands that need QEMU's window:
  `MINIOS_SCREEN=1 cargo pc` and typing into `cargo pc --release`.
- ~~CI: run the tests automatically on each push~~ Written (D135); its
  first run on GitHub is still to be seen.
- ~~Pin the Rust version, then fix the clippy lints in older code~~
  Done (D135), with byte-for-byte reproducible release builds.
- Rename `card:` on the PC (the shell's help text says "the SD card"), and
  the comment in `user/shell/src/main.rs` that says the same.
- Try the build and the PC runner on Linux, where QEMU's UEFI firmware is
  not at Homebrew's path.
- Decide whether SECURITY.md's three "(proposed)" sections (principles,
  coding rules, the per-milestone check) are adopted.
- Step-by-step guides for adding a request and adding a board.

**Alongside:** kernel tests run headless in QEMU. Once the board is
available, demos also run on the Pi.


## B5 decision brief (decided 2026-12-20: D66 to D71)

Raza took all five picks. Question 3 is to be revisited after B9 with speed
measurements.

B5 runs the first code the kernel does not trust. Programs run at EL0 and
have to ask the kernel for everything.

| # | Question | Options | Recommended |
|---|---|---|---|
| 1 | How does a program hold its permissions? | Numbered tickets kept by the kernel, each saying what it opens and what is allowed; or secret codes the program holds, which can leak or be guessed | Numbered tickets |
| 2 | What if a program makes a bad request? | Return an error, or end the program | Return an error. End it if it touches memory that is not its own |
| 3 | Can the kernel always see programs' memory? Today it can reach all memory (D60) | Only while handling a request (slower), or always (a kernel bug could expose every program) | Only while handling a request |
| 4 | How much memory can a program use? | A limit set by whoever starts it, or no limit | A limit, taken out of the starter's own share |
| 5 | Do programs load at random addresses? | Now, or later | Now, since it is harder to add afterwards |

Proposed split: **B5a** runs one program safely. **B5b** adds permissions and
lets programs start others.

**Done when** a program can make requests, a crashing one ends without
hurting anything else, and a set of hostile programs fails to break out.

## B5b decision brief (decided 2026-12-20: D73 to D78)

Raza took all six picks: print and start-program tickets only; handed over
only at start, whole; programs end with their starter; a starter can wait for
its own programs; programs to start are named by ticket number.

**Done when** a program starts another with only some of its tickets and part
of its memory, the new one cannot use anything it was not given, everything
a starter started ends with it and the memory comes back, and hostile
programs fail with forged tickets, tickets they never had, too much memory,
and starting without permission.

## B9b decision brief (decided 2026-12-29: D119 to D123)

Raza took the picks: MiniOS's own letters on the screen (more fonts later);
programs reach the kernel through a software interrupt; programs' page
tables hold only a door into the kernel, against Meltdown; one shell typed
from the keyboard, with serial input in test builds only.

**Done when** on QEMU's PC the shell and all its commands work from the
keyboard with output on the screen (and over serial in test builds), the
B8 attack suite gets the same results as on the Pi, a program's page
tables are shown to hold nothing of the kernel beyond the door, and every
Pi test keeps passing.

## B9c decision brief (decided 2026-12-30: D126 to D131)

Raza took the picks: one disk with a boot partition and a MiniOS partition
(GPT); Intel's IOMMU first, AMD later; the disk polled and every device
interrupt blocked; signing with the usual tools at build time and a test
key per machine; programs stay built in and the disk is read-only. Against
DMA: every device blocked but the disk, which reaches only a fixed mailbox
whose contents are copied out before they are checked; bus mastering off
for the rest; a device outside the IOMMU's watch keeps the disk off. Every
feature is tested for correct behaviour and for wrong behaviour.

**To do later:** close the DMA window before the kernel turns the IOMMU on
(while the firmware and loader run). AMD's IOMMU.

## B9 decision brief (decided 2026-12-28: D110 to D117, details D118)

Raza took the picks: one kernel for both machines, tested on both; our own
UEFI loader; a PS/2 keyboard and text on the screen in B9 so MiniOS can be
used from a VM's window; a SATA disk; the IOMMU required for devices that
copy memory; NX, SMEP and SMAP required, CET when present; Secure Boot with
our own key as the last step. Open: the font for the screen, and which VM
to try on Windows.

Split: **B9a** boots the PC (printing, interrupts, memory, threads).
**B9b** runs programs, the shell, the keyboard and the screen. **B9c** adds
the disk, the IOMMU and Secure Boot.

**Done when** on QEMU's PC MiniOS starts through UEFI, the shell and all
programs work from the serial line and from the keyboard and screen, and
the B8 attack suite gets the same results as on the Pi; the disk works only
through the IOMMU and a device aimed at other memory is blocked; a CPU
without NX, SMEP or SMAP is refused; a tampered loader is refused under
Secure Boot; and every test keeps passing on the Pi.

## B8 decision brief (decided 2026-12-23: D101 to D109)

Raza took the picks: fix the gaps that only lack a test and the ways to hog
the machine (login, signing, taking tickets back and encrypted storage wait);
attack with hostile programs, random request chains in QEMU and a review of
every `unsafe` block; always fix anything that gets a program out or crashes
the kernel; every tested defense names its test, checked by a test; no real
hardware yet. A guided fuzzer on the Mac is undecided.

**Done when** every row of `SECURITY.md` is either tested by a named test
that exists or recorded as a gap; waiting programs are woken instead of
checking every 10 ms; a server that never answers, a program that prints
without end, and a flood of input cannot stall the rest; and the new attacks
have run and their results are in `EXPERIMENTS.md`.

## B7 decision brief (decided 2026-12-22: D94 to D100)

Raza took all picks: only the shell reads the keyboard; a command gets
tickets for exactly what was typed; commands stay built into the kernel
(loading approved programs from the card is a later step); `ps` needs a
ticket and never sees addresses; Ctrl-C is a hard stop through the child
ticket, with "ask first, then force" once SD writes exist; a crashed shell
is restarted at most 3 times a minute.

**Done when** commands typed over the serial port run `ls`, `cat`, `ps`,
`help` and `echo`; each command can reach only what its line named; no other
program can read the keyboard; Ctrl-C stops a command that runs forever; and
a crashing shell comes back, then gives up after its limit.

## B6b decision brief (decided 2026-12-21: D89 to D93)

Raza took all picks: a copy of the file-system program per disk; the SD
ticket covers one data section of the card, found by the kernel from the
partition table; the driver checks, steps aside and gives up after a time
limit; the standard EMMC controller; modern cards only.

**Done when** a program reads a file from the SD card's data section, cannot
read the boot section or past the end of its section, a missing, damaged or
silent card gives errors instead of a crash or a freeze, and the memory
disk keeps working whatever the card does.

## B6 decision brief (decided 2026-12-21: D80 to D86)

Raza took all picks: call and wait; folder tickets with the kernel naming
the asker; read-only; FAT32 for both disks; a small kernel SD driver
without DMA, with files moving to the PC's own disk in B9; Rust programs
loaded by an early strict loader. Built as B6a (talking, file system,
memory disk) then B6b (SD card).

**Done when** a program given a folder ticket opens and reads a file from
it, cannot open anything outside it (`..`, made-up tickets, another
program's open files), the file-system program survives random and
booby-trapped disks, and a crashed file system gives its askers an error
instead of hanging them.

