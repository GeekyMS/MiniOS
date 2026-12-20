# MiniOS security

MiniOS is a security-focused OS: security is its core purpose, designed in
from the start (D31). This file records what we defend against, how, and
where each defense gets built. Read it before every milestone and update it
in the same commit as the code.

**Status: B4 done. The kernel protects its own memory and runs threads of its
own. It runs no programs yet, so the defenses against them are still
planned.** Nothing here counts as a defense until a
test attacks it and the attack fails.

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
| A2 | Injecting code and running it | No memory is both writable and executable (W^X) | B3, B5 | Tested for the kernel, enforced twice: by the page rules and by the processor (WXN). Programs: B5 |
| A3 | Tricking the kernel into running user memory | User pages never executable by the kernel (PXN) | B3, B5 | Planned |
| A4 | Stack overflow into nearby memory | Unmapped guard page under every stack | B3, B4 | Tested for the kernel, including steps larger than the guard page. Programs: B5 |
| A5 | Return/jump-oriented programming (reusing existing code) | Reduced by A1 and address randomization. The Pi 3/4 CPUs have no pointer authentication or branch target checks | B5+ | Planned, partial at best |
| A6 | Guessing addresses | Random program layout (ASLR), seeded by the hardware random number generator | B5+ | Planned |
| A7 | Reading leftover data from freed memory | Pages zeroed before they are given to a program | B3 | Tested: wiped when freed, and before first use with junk planted before boot |
| A8 | Integer overflow in sizes and addresses | Checked arithmetic on anything untrusted; overflow checks on in release builds | All | Partial: time sums in the core saturate (tested); overflow checks on in release |

### Attacks from programs on the kernel
| # | Attack | Planned defense | Where | Status |
|---|---|---|---|---|
| B-1 | Bad pointer passed to a syscall | One checked copy-in/copy-out path, using the CPU's unprivileged load/store instructions. These CPUs lack PAN, which would block accidental access in hardware | B5 | Planned |
| B-2 | Changing an argument after it was checked (TOCTOU) | Copy into the kernel once, then check and use only the copy | B5 | Planned |
| B-3 | Malformed syscall arguments | Parsed into typed values at the boundary; fuzzed | B5 | Planned |
| B-4 | Crashing the kernel through a panic | No panic reachable from user input: return errors, kill only the offender | B4, B5 | Partial: crashes and faults stop the machine for good (tested). A refused request can be survived, but code that does not check, including the core, still stops the machine |
| B-5 | Kernel data leaking out (addresses, registers, padding) | Registers cleared on return to user mode; no kernel addresses shown to programs | B2, B5 | Planned |
| B-6 | Races in the kernel | Clear lock ownership, invariant checks; matters more with multicore | B4 | Partial: shared data sits behind a lock that pauses interrupts, tested with competing threads. One core only |

### Attacks between programs
| # | Attack | Planned defense | Where | Status |
|---|---|---|---|---|
| C1 | Reading or changing another program's memory | Separate page tables per process | B5 | Planned |
| C2 | Gaining privileges | Capabilities (D32): no access that was not handed over | B5 | Planned |
| C3 | Confused deputy (tricking a privileged program into misusing its access) | Capabilities (D32): the request carries its own access | B5, B7 | Planned |
| C4 | Child processes inheriting too much | `spawn` lists exactly what the child gets (D34) | B5 | Planned |
| C5 | Using up CPU, memory or process slots | Preemption, plus per-process limits | B4, B5 | Partial: thread count and name length capped; no thread can keep the processor or run without being charged (tested). Memory per process: B5 |

### Files, programs and supply chain
| # | Attack | Planned defense | Where | Status |
|---|---|---|---|---|
| D-1 | Malicious program file | Strict ELF loader with bounds checks; rejects writable+executable segments; fuzzed on the Mac | B7 | Planned |
| D-2 | Malicious file system image | Same treatment for the FAT32 parser | B6 | Planned |
| D-3 | Path tricks such as `../` | Paths resolved in one place, relative to what was granted | B6 | Planned |
| D-4 | Tampered or unknown programs | Signed programs (D35) | B7 | Planned |
| D-5 | Malicious dependency | Dependencies kept minimal, versions locked, each one justified in `DECISIONS.md` | All | Partial: core and kernel have no third-party code (D43) |

### Hardware and physical access
| # | Attack | Planned defense | Where | Status |
|---|---|---|---|---|
| E1 | Spectre-type CPU leaks | The Pi 4's CPU is affected by several variants; the Pi 3B's simpler CPU is reported not to be. Mitigations to be studied | B5+ | Gap for now |
| E2 | Swapping or editing the SD card | Needs signed boot, planned for later (D35). The Pi 4 offers it; the Pi 3B has no equivalent we can rely on | Later | Gap |
| E3 | Stealing the SD card to read its data | Encrypted storage | Later | Gap |
| E4a | A program using the GPU or a DMA device to reach memory it was not given | Every route closed to programs (D38, below) | B3, B5 | Partial: the kernel maps only the device pages it uses, and touching the DMA controller faults (tested). The GPU mailbox shares a page with the interrupt controller, so the kernel itself could reach it. Programs: B5 |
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
| Using a null or leftover low address | The whole low half is switched off until programs need it |
| Reaching devices the kernel does not use | Not mapped |
| Finding secrets in reused memory | Wiped when freed |
| Asking for more memory than exists | Refused |

Known gaps:
- For a moment during boot, before the real rules are on, the first 4 MB is
  writable and runnable. Nothing from outside has been read at that point.
- The kernel can reach all free memory at a predictable address (D60).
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
is why programs will not be kernel threads but run at EL0 (B5).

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
