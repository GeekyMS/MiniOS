# MiniOS security

MiniOS is a security-focused OS: security is its core purpose, designed in
from the start (D31). This file records what we defend against, how, and
where each defense gets built. Read it before every milestone and update it
in the same commit as the code.

**Status: B7 done. The kernel runs untrusted programs at EL0, each in its
own memory, and survives a set of hostile ones. Programs can do only what
their tickets allow (D66), and start other programs with part of what they
hold. The file system is a program like any other (D33), reached by
messages, and a folder ticket reaches only that folder (D81). The SD card
is read by a small kernel driver without DMA, and programs reach only its
data section, through their own copy of the file system (D89, D90). The
shell is the only program that can read the keyboard, and starts each
command with tickets for exactly what its line names (D94, D95).** Nothing
here counts as a defense until a test attacks it and the attack fails.

Hardware facts below were written from general knowledge of the boards.
Check each one against the ARM and Raspberry Pi documentation in the
milestone that relies on it.

## Principles (proposed, follow from D31)

1. **Deny by default.** A program starts with no access. Everything it can
   reach was granted to it.
2. **Never trust input from outside the kernel:** syscall arguments, user
   pointers, program files, file system images, serial input.
3. **Small trusted core.** Less code in the kernel means less to attack.
4. **Assume something will be broken into.** One compromised program must
   not give access to the others or to the kernel.
5. **Fail closed.** If a check cannot finish, the answer is no.
6. **No home-made cryptography.**
7. **Every defense has a test that attacks it.**
8. **Be honest.** Known gaps are written down here.

## Attacks and planned defenses

Status: Planned, Partial, Tested, or Gap (known, not defended).

### Memory attacks
| # | Attack | Planned defense | Where | Status |
|---|---|---|---|---|
| A1 | Buffer overflow, use-after-free, double free in the kernel | Safe Rust; `unsafe` only in small reviewed modules | All | Partial: `unsafe` only where there is no way without it (D59), all in `arch` and `board`, and counted by a test |
| A2 | Injecting code and running it | No memory is both writable and executable (W^X) | B3, B5 | Tested for the kernel and for programs (running written memory, the stack, writing code). Program tables are checked against the rule when each program starts |
| A3 | Tricking the kernel into running user memory | User pages never executable by the kernel (PXN) | B3, B5 | Tested: program memory is not in the kernel's view at all (D68). PXN is also set on every program page and link (checked on the Mac) |
| A4 | Stack overflow into nearby memory | Unmapped guard page under every stack | B3, B4, B5 | Tested for the kernel, including steps larger than the guard page, and for programs |
| A5 | Return/jump-oriented programming (reusing existing code) | Reduced by A1 and address randomization. The Pi 3/4 CPUs have no pointer authentication or branch target checks | B5+ | Planned, partial at best |
| A6 | Guessing addresses | Random program layout (ASLR), seeded by the hardware random number generator | B5 | Tested: code, stack and extra memory at a random page in their own gigabyte, about 27 bits each (D72). The generator's quality is not checked |
| A7 | Reading leftover data from freed memory | Pages zeroed before they are given to a program | B3, B5 | Tested for the kernel and for programs: wiped when freed, and before first use with junk planted before boot |
| A8 | Integer overflow in sizes and addresses | Checked arithmetic on anything untrusted; overflow checks on in release builds | All | Partial: time sums in the core saturate (tested); overflow checks on in release |

### Attacks from programs on the kernel
| # | Attack | Planned defense | Where | Status |
|---|---|---|---|---|
| B-1 | Bad pointer passed to a syscall | One checked copy path. These CPUs lack PAN, so instead the kernel looks the address up in the program's own records and copies through the window, one page at a time (D68) | B5 | Tested: kernel addresses, null, wrap-around, unmapped pages, the stack gap and ranges running off the end are all refused |
| B-2 | Changing an argument after it was checked (TOCTOU) | Copy into the kernel once, then check and use only the copy | B5 | Done by design, not attacked: text is copied once. A program has one thread and the processor one core, so nothing of it runs during its request |
| B-3 | Malformed syscall arguments | Parsed into typed values at the boundary; fuzzed | B5 | Tested: decoding checked on the Mac; 20,000 random requests per run, twice |
| B-4 | Crashing the kernel through a panic | No panic reachable from user input: return errors, kill only the offender | B4, B5 | Tested: 22 kinds of program crash end only that program, twice per run. Kernel crashes still stop the machine (D48). Code that does not check, including the core, still stops the machine |
| B-5 | Kernel data leaking out (addresses, registers, padding) | Registers cleared on return to user mode; no kernel addresses shown to programs | B2, B5 | Tested: programs start with every register zero, and all registers, flags and the thread pointer survive requests, interrupts and switches to other programs. Programs cannot read the console |
| B-6 | Races in the kernel | Clear lock ownership, invariant checks; matters more with multicore | B4 | Partial: shared data sits behind a lock that pauses interrupts, tested with competing threads. One core only |

### Attacks between programs
| # | Attack | Planned defense | Where | Status |
|---|---|---|---|---|
| C1 | Reading or changing another program's memory | Separate page tables per process | B5 | Partial: own page tables and address-space number per program, all its pages checked to be its own at start. No test has one program aim at another's address yet |
| C2 | Gaining privileges | Capabilities (D32): no access that was not handed over | B5 | Tested: printing and starting need tickets; forged, missing and wrong-kind tickets are refused |
| C3 | Confused deputy (tricking a privileged program into misusing its access) | Capabilities (D32): the request carries its own access | B5, B7 | Partial: every request names the ticket it uses, and the kernel stamps every message with the caller's ticket number, so the file system acts with the caller's access, never its own (tested). The shell holds both whole-disk tickets and acts for the person typing: it opens only what the line names and hands on only that (D95, tested) |
| C4 | Child processes inheriting too much | `spawn` lists exactly what the child gets (D34) | B5 | Tested: a started program gets only the tickets chosen and memory lent out of its starter's limit |
| C5 | Using up CPU, memory or process slots | Preemption, plus per-process limits | B4, B5 | Partial: thread count and name length capped; no thread or program can keep the processor or run without being charged (tested). Memory limit per program, page tables included (tested). Programs started by programs share their first ancestor's limit (tested with a program that keeps starting copies of itself). Not limited: how much a program with the print ticket prints |

### Files, programs and supply chain
| # | Attack | Planned defense | Where | Status |
|---|---|---|---|---|
| D-1 | Malicious program file | Strict ELF loader with bounds checks; rejects writable+executable segments; fuzzed on the Mac | B6, B7 | Partial: the loader (D85) is tested on the Mac with an attack per rule and 50,000 damaged files, and in QEMU with a real program made writable and runnable. Programs still come only from inside the kernel (D96) |
| D-2 | Malicious file system image | Same treatment for the FAT32 parser | B6 | Tested: the reader is tested on the Mac with hand-made traps (chains that loop or leave the disk, lying sizes and headers) and 20,000 damaged disks, and runs outside the kernel. In QEMU, SD cards with damaged partition tables, a random data section and damaged folders change nothing but that card's own file system |
| D-2b | Malicious or broken SD card | The card's answers are checked, every wait has a time limit, no DMA (D91, D93) | B6 | Partial: the driver is tested on the Mac against a fake card that goes silent, stays busy, reports errors or answers garbage (3,000 random runs); in QEMU with missing and old cards. Real hardware not yet tried |
| D-3 | Path tricks such as `../` | Paths resolved in one place, relative to what was granted | B6 | Tested: `..`, `.`, a leading `/` and empty parts are refused; from a folder ticket, nothing outside it can be named |
| D-4 | Tampered or unknown programs | Signed programs (D35) | After B7 | Planned: until then no program comes from outside the kernel (D96). How programs from the card will be approved (a signature library, our own signature code, or a list of fingerprints in the kernel) is undecided |
| D-5 | Malicious dependency | Dependencies kept minimal, versions locked, each one justified in `DECISIONS.md` | All | Partial: core and kernel have no third-party code (D43) |

### Hardware and physical access
| # | Attack | Planned defense | Where | Status |
|---|---|---|---|---|
| E1 | Spectre-type CPU leaks | The Pi 4's CPU is affected by several variants; the Pi 3B's simpler CPU is reported not to be. Mitigations to be studied | B5+ | Gap for now |
| E2 | Swapping or editing the SD card | Needs signed boot, planned for later (D35). The Pi 4 offers it; the Pi 3B has no equivalent we can rely on | Later | Gap |
| E3 | Stealing the SD card to read its data | Encrypted storage | Later | Gap |
| E4a | A program using the GPU or a DMA device to reach memory it was not given | Every route closed to programs (D38, below) | B3, B5 | Partial: the kernel maps only the device pages it uses, and touching the DMA controller faults (tested). Programs get no device pages at all: their tables are checked to hold only program memory. The GPU mailbox shares a page with the interrupt controller, so the kernel itself could reach it |
| E4b | The GPU firmware itself being malicious or buggy | Cannot be prevented on the Pi. Smallest firmware, replaced only through signed boot on a Pi 4 | Later | Gap on the Pi, reduced only |
| E5 | Physical attacks (bus probing, fault injection, power analysis) | Proposed out of scope | - | Gap |

## Boot (B1)

Each was attacked by a test, and the test was seen to fail with the defense
removed. All of this has run in QEMU only, not yet on a real Pi.

| Attack or fault | Defense |
|---|---|
| Other cores sent into the kernel | They stop before touching any memory |
| Started at an unexpected privilege level | Refuses to boot |
| Started on the wrong board | Stops before touching hardware |
| Kernel crash used to retry an attack | Stops for good, no reboot (D48) |
| Floating point used in the kernel | The processor refuses it (D44) |
| Debug exit left in a real kernel | Does not compile; the finished image is also scanned (D49) |

## Interrupts and faults (B2)

| Attack or fault | Defense |
|---|---|
| Kernel uses a bad address or a destroyed stack | Reported from a separate emergency stack, then stops |
| Crash report helps an attacker | Release builds print only the kind of crash (D52); the finished image is scanned |
| Kernel calls up to EL2 or the firmware at EL3 | Both end in code that stops the core. The processor cannot switch off calls to EL2 here, so they are caught instead |
| Constant input (every byte value) | Fixed buffer that drops the extra (D53); bounded work per interrupt and per loop |
| Control codes sent to the watching terminal | Only printable characters are echoed |
| Typed input left in memory | Wiped from the input buffer once read |
| Interrupt handler corrupts the interrupted code | All registers restored, checked by a test |

Not tested: an interrupt from an unexpected device, garbled serial input,
and the Pi 4, which has no interrupts yet (D54).

## Kernel memory (B3)

Each was attacked by a test, and the test was seen to fail with the defense
removed.

| Attack or fault | Defense |
|---|---|
| Changing the kernel's code or constants | Read-only |
| Running data as code | Not runnable, enforced twice |
| Stack overflow, or running off the heap | Unmapped gap next to each, reported as such |
| Using a null or leftover low address | While the kernel runs, the low half shows an empty, read-only table |
| Reaching devices the kernel does not use | Not mapped |
| Finding secrets in reused memory | Wiped when freed |
| Asking for more memory than exists | Refused |

Known gaps:
- For a moment during boot, before the real rules are on, the first 4 MB is
  writable and runnable. Nothing from outside has been read at that point.
- ~~The kernel can reach all free memory at a predictable address (D60).~~
  Fixed in B5a: it sees only its own 28 MB (D68).
- Writing past one heap allocation into the next is not detected.
- Data copied to the stack or registers is not wiped.

## Threads (B4)

Each was attacked by a test, and the test was seen to fail with the defense
removed.

| Attack or fault | Defense |
|---|---|
| Never giving up the processor | The timer takes it away |
| Cheating the scheduler by leaving just before each tick | Every turn is charged |
| Seeing or changing another thread's registers | All saved and restored |
| Overflowing into another thread's stack | Unmapped gap below every stack |
| Finding secrets on an ended thread's stack | Wiped |
| Using an old handle to reach a newer thread | Handles are never reused |
| A crash that leaves damaged data behind | The whole machine stops (D63) |

Starting too many threads is also refused (tested, not by removing it).

Known gap: kernel threads share all kernel memory and trust each other. That
is why programs are not kernel threads but run at EL0 (B5).

## Programs (B5a)

Each was attacked by a hostile program, in two rounds per run, and the test
was seen to fail with the defense removed (see `EXPERIMENTS.md`).

| Attack | Defense |
|---|---|
| Reading, writing or running kernel memory | Not open to programs. The program is ended |
| Using memory it was not given, including null | Not mapped. Ended |
| Changing its own code, running its data or stack | Code read-only, data never runnable. Ended |
| Running off its stack | Unmapped page below it. Ended |
| Pausing interrupts to keep the processor | Forbidden instruction. Ended; the timer takes the processor anyway |
| Reading system registers, changing page tables, calling EL2 or EL3, returning to the kernel, waiting for interrupts, cache instructions | Forbidden. Ended |
| Reading the clock or cycle counter for timing attacks | Switched off for programs. Ended |
| Floating point, breakpoints, misaligned jumps | Ended |
| Bad requests and bad addresses in requests | Refused with an error, and the program goes on (D67) |
| 20,000 random requests | All survived |
| Kernel values left in registers | Every register set from the program's own saved values |
| Taking all memory | Limit per program, page tables included (D69) |
| Finding old data in new memory | Wiped before first use and when freed |
| Predicting where things are | Random places (D70) |
| Passing for the kernel, or sending control codes to the terminal | Every line tagged with the program's name; control codes replaced |
| A kernel bug reading program memory | Not in the kernel's view: only one page at a time, through the window (D68) |
| A program that never stops | Shares the processor like any thread; the kernel kept running |

Known gaps:
- **Not checked in QEMU:** that the processor forgets a finished program's
  translations before its address-space number is reused. QEMU does not
  keep stale translations the way real hardware can, so removing that step
  went unnoticed (see `EXPERIMENTS.md`). It needs real hardware to test.
- A program can still time things by counting its own loop.
- Debug builds show where a program failed, including its addresses. Release
  builds do not (D52).
- If a request for memory fails halfway, the pages already added stay with
  the program and count against its limit.
- The kernel memory a program costs outside its pages (about 500 bytes of
  records, and a thread stack that stays with its slot) is not counted
  against its limit.
- Programs cannot use floating point yet.
- Spectre-type leaks (E1) are not addressed; programs run on the Pi 3 only,
  whose processor is reported not to be affected.
- None of this has run on a real Pi yet.

Found and fixed while testing: the idle loop could hold the printing flag
while threads waited for it, freezing the machine (see `EXPERIMENTS.md`). A
program could not cause it on purpose, but it was a way to stop everything.

## Tickets (B5b)

Attacked by hostile programs, two rounds per run, and each defense removed
to see the test fail (see `EXPERIMENTS.md`).

| Attack | Defense |
|---|---|
| Printing without the print ticket | Refused (D73) |
| Making up a ticket number, or using one of the wrong kind | Refused: tickets live in the kernel, and the program only names a slot |
| Starting a program without a start ticket, or a program it has no ticket for | Refused (D78) |
| Handing a program more tickets than it holds, or handing over a ticket for a program it started | Refused (D74) |
| Giving a started program more memory than it has | Refused: the memory is lent out of its own limit (D79) |
| A program that keeps starting copies of itself | Stops at the first one's limit |
| Leaving programs running after it ends | Everything it started is stopped first (D76) |
| Waiting twice, or for a program it did not start | Refused (D77) |
| Losing memory by starting and waiting many times | Every loan is paid back (tested with 20 in a row) |

Known gaps:
- Tickets cannot be taken back or handed over once a program runs (D74). A
  program that should lose a ticket has to be ended.
- A ticket is all or nothing (D75): the print ticket allows any amount of
  text, as fast as the processor allows.
- A program that is stopped because its starter ended gets no warning and
  no chance to clean up. Nothing it holds needs cleaning up yet.
- A starter waiting for its programs to end checks every 10 ms, so ending a
  large tree takes a little while; the processor is shared fairly meanwhile.

## Files and talking between programs (B6a)

Attacked by hostile programs in QEMU, two rounds per run, and on the Mac
for the disk reader and the program loader. Each defense was also removed
to see a test fail (see `EXPERIMENTS.md`).

| Attack | Defense |
|---|---|
| Reading outside the folder it was given, with `..`, `/`, `.` or empty parts | Refused before the disk is read (D81, D88) |
| Forging a ticket, or one for another folder or file | Tickets live in the kernel; the number on each is chosen by the file system and stamped by the kernel (D81) |
| Using a file ticket as a folder, a folder as a file, or a ticket of the wrong kind | Refused |
| Malformed messages: empty, unknown, cut short | Refused; the file system reads only the bytes that arrived |
| Messages longer than allowed, or from or into memory it does not have | Refused by the kernel |
| Getting the kernel to write into its own code or constants (a way round W^X) | The kernel writes into a program only where the program could write itself |
| An answer bigger than the room the caller gave | Refused, never cut or overrun |
| Filling its ticket list with opened files | Refused when full; it can give tickets up |
| A server that answers when nobody asked, sends too much, or takes a message too big for it | Refused; the caller is told |
| A server that crashes while a caller waits | The caller, and every later caller, is told nobody serves the point (D86) |
| A booby-trapped disk | The reader checks every number, bounds every chain, and runs as a program: at worst it crashes alone |
| A program file with writable code, fix-ups into code, libraries, or parts out of bounds | Refused by the loader before any memory is used (D85) |

Known gaps:
- **A server can keep a caller waiting forever** by never answering. The
  caller trusts its server to answer; there are no time limits yet. Only the
  kernel starts servers (one: the file system), so only a bug can do this
  for now.
- A program that calls a point it serves waits for itself forever. It harms
  only itself.
- If the file system crashes, nothing restarts it (D86). Programs get an
  error from then on.
- Tickets cannot be taken back (D74). A file ticket stays usable while the
  file system runs; harmless while files are read-only (D82).
- Only short (8.3) names (D88).
- Each waiting message holds up to 1 KB of kernel memory. Each program can
  have only one message waiting, so the total is bounded by the number of
  programs.
- Rust programs make requests through one small `unsafe` module in their
  runtime (D88). It cannot weaken the kernel, which treats every program as
  hostile.
- The disk reader has not been run on a damaged disk inside QEMU; it is
  tested on the Mac, where the same code runs.
- **Kernel stack depth is not measured by any test.** Each kernel thread has
  32 KB. The test kernel's check thread once ran off its stack (caught by
  the guard page, so the machine stopped cleanly). The cause was its own
  lists, which were then moved to the heap. Checked by hand from the
  compiled frame sizes: the deepest path a program can trigger (starting
  another program) uses about 7 KB in the release kernel. A test that
  records each stack's deepest point would catch growth automatically.

## The SD card (B6b)

Attacked by hostile programs in QEMU (two at once, sharing the card), by
booby-trapped card images in QEMU, and on the Mac with a fake card. Each
defense was also removed to see a test fail (see `EXPERIMENTS.md`).

| Attack | Defense |
|---|---|
| Reading the boot files, or any block outside the data section | The disk ticket covers the data section only; block numbers count from its start and are checked against its end before the card is asked, so no number wraps round to another section (D90) |
| A partition table that points the data section at the boot files, past the end of the card, or over another section | Refused; the card is not used, and the memory disk works as before |
| A card that never answers, stays busy, or stops in the middle of a read | Every wait has a time limit; the read fails and other threads keep running meanwhile (D91) |
| A card that answers garbage or reports errors | Every answer is checked; the command and data lines are reset and the read fails (D93) |
| A damaged file system on the card | Read by the card's own copy of the file-system program: at worst that copy fails alone (D89) |
| Getting the controller to copy memory itself (DMA) | Never turned on: the driver cannot name the DMA address registers, and the DMA bit is cleared both in the driver and where the register is written (D84) |
| Two programs reading the card at once | One at a time; the other waits, letting other threads run |

Known gaps:
- **Not tried on real hardware.** QEMU's SD controller is forgiving: real
  ones need short delays between some register writes, and the clock
  speed assumed here (at most 250 MHz) has not been checked on a Pi.
- The board-level guard that clears the DMA bit is not tested by itself:
  QEMU cannot show whether DMA ran, and the driver never asks for it.
- Card errors are not retried. One bad read is an error to the program.
- Nothing stops a program with the card ticket from reading as fast as it
  can, keeping others waiting for the card. Only the file system holds it.
- A card swapped while running is not noticed: the kernel keeps the data
  section it found at start.
- The card is not checked for tampering (E2) or encrypted (E3).

## The shell (B7)

Attacked by a hostile command started through the shell in QEMU, by typed
escape codes and a flood of every byte value, by a program that crashes as
soon as it starts, and on the Mac with 200,000 random keys. Each defense was
also removed to see a test fail (see `EXPERIMENTS.md`).

| Attack | Defense |
|---|---|
| A program reading what is typed (a keylogger) | Only the holder of the keyboard ticket can read keys. The kernel gives it to the shell alone, and it can be neither passed on nor dropped (D94) |
| A program printing as if it were the shell or the kernel | Showing text untagged also needs the keyboard ticket; everything else printed is still tagged with its program's name |
| A command reaching more than its line names | The shell opens exactly the folder or file named and gives the command that ticket and its print ticket, nothing else; `ps` gets only the program list (D95) |
| Typed escape codes, or a program, sending control sequences to the terminal | The shell drops escape sequences and control keys; the kernel turns anything but printable text, new line and backspace into `?` before showing it |
| A command that never ends | Ctrl-C stops it at once, wherever it is, and its own programs end with it (D98) |
| One program stopping another's command | Stopping needs the child ticket, which only the starter holds |
| Learning addresses from `ps` | The program list carries a number, a state, a memory limit, processor time and a name, and no address (D97) |
| Seeing the program list at all | Needs its own ticket, which only the shell, and through it `ps`, holds |
| A shell that crashes, or crashes as soon as it starts | A fresh shell with fresh tickets, at most three times a minute; then the kernel says so and stops trying (D99) |
| A very long line, or a long text for a command | Lines stop at 128 characters; a command's text is at most 256 bytes, checked by the kernel |
| A flood of input | The input buffer drops and counts what it cannot hold; the shell carries on afterwards |

Known gaps:
- **No login.** Whoever reaches the serial port is the user, with every
  ticket the shell holds.
- The shell itself can show untagged text, so a bug in it could print
  something that looks like a kernel line. Control codes are still removed.
- The restart limit is tested with a stand-in program that crashes, not by
  crashing the real shell.
- During a flood, input interrupts take nearly all of the processor: in one
  QEMU run about 850,000 of 1,048,576 bytes were dropped in one go and the
  shell barely ran until the flood stopped. A real serial port at 115,200
  baud delivers about 11,500 bytes a second, far less than QEMU did.
- `ps` shows every program's processor time, which says a little about what
  other programs are doing. Only `ps` gets the list.
- Waiting is still done by checking every 10 ms: the shell and each file
  system use about 4% of the processor while idle (seen with `ps`).
- Keys typed while a command runs are dropped, except Ctrl-C. A password
  typed then is lost, not leaked.
- Typed keys are wiped from the input buffer, the kernel's copy and the
  shell's line, but no test checks that they are gone.
- A command's text comes from the person typing and is passed as it is;
  each command must treat it as untrusted.

## The GPU and DMA path (D38)

On the Pi the GPU starts first, loads our kernel, and can read and write all
memory. The CPU's page tables do not apply to it. The same goes for any
device that does DMA (copies memory without the CPU).

Planned measures:
1. Programs never get access to the GPU mailbox, GPU, DMA controller or
   other DMA-capable device registers. Only the kernel maps them.
2. The kernel sends the GPU a short fixed list of requests. There is no way
   for a program to pass one through. The mailbox can ask the GPU to run
   code, so that request is never on the list.
3. Replies from the GPU are treated as untrusted input.
4. No DMA where the CPU can copy the data itself (serial, SD card). If DMA
   is needed later, the kernel checks every address and length.
5. The smallest firmware variant, with the least memory given to the GPU.
6. On a Pi 4, signed boot later (D35), so the firmware cannot be swapped.

Attack tests: a program that tries to reach each of those registers must be
killed.

What remains: if the firmware itself is malicious or has a hole, it controls
the machine and MiniOS cannot detect it.

## Moving to a normal machine (D37)

| Topic | Raspberry Pi 3/4 | Typical modern PC (x86-64) |
|---|---|---|
| Devices reaching memory (DMA) | Nothing restricts them | An IOMMU can limit each device to chosen memory. The kernel must turn it on and set it up |
| GPU | Starts first, sees all memory | An ordinary device, can sit behind the IOMMU |
| Closed code below the OS | GPU firmware | UEFI, system management mode, Intel ME or AMD PSP. Still there, still trusted |
| Signed boot | Pi 4 only | UEFI Secure Boot, usually with a TPM to hold keys |
| Blocking accidental kernel access to user memory | Missing (no PAN) | SMEP and SMAP |
| Protecting return addresses | Missing | Shadow stacks on newer CPUs (CET) |
| CPU leaks (Spectre, Meltdown) | Fewer known variants | More variants, more mitigations needed |
| Ports that can attack memory | Few | PCIe and Thunderbolt, need the IOMMU |
| Drivers | A few fixed devices | Many different devices, so a larger attack surface |

The kernel uses the protections a machine has and reports at boot which ones
are missing, rather than silently running without them.

## Secure coding rules (proposed)

- `minios-core` is `#![forbid(unsafe_code)]`.
- In `kernel`, `unsafe` lives only in hardware-facing modules. Every block
  has a `// SAFETY:` comment saying why it is sound.
- No `unwrap`, `expect`, `panic!`, unchecked indexing or unchecked
  arithmetic on anything that came from outside the kernel.
- Parsers of untrusted data are written to run on the Mac too, so they can
  be fuzzed there.
- Secrets are never logged and are compared in constant time.
- Security checks stay on in release builds.

## Per-milestone security gate (proposed)

1. Before: list the attack surface the milestone adds, in its decision brief.
2. During: follow the rules above.
3. After: run attack tests, review every `unsafe` block, update the Status
   column, and write down new gaps.

## Open decisions

None at the design level. S1-S6 are decided (D32-D36, D39). Each milestone's
brief raises its own.
