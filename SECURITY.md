# MiniOS security

MiniOS is a security-focused OS: security is its core purpose, designed in
from the start (D31). This file records what we defend against, how, and
where each defense gets built. Read it before every milestone and update it
in the same commit as the code.

Nothing here counts as a defense until a test attacks it and the attack
fails (D104). Gaps are written down, not hidden.

**Status (2026-12-30): milestones B0 to B9c are done, in QEMU only.** The
kernel runs untrusted programs in user mode on a Raspberry Pi 3 and an
x86-64 PC, each in its own address space, with only the tickets
(capabilities) it was handed. The file system runs as a program. On the
PC, the disk is used only behind the IOMMU, and the firmware starts only a
loader signed with MiniOS's key. Nothing has run on real hardware yet.

## Reporting a vulnerability

Please report security problems privately, through GitHub's private
vulnerability reporting: the repository's **Security** tab, then **Report
a vulnerability**. Do not open a public issue for them.

Include the commit you tested, the machine (QEMU Pi 3, QEMU PC, or real
hardware, and the QEMU version), how to reproduce it, and what you
expected to happen instead. MiniOS is a research project maintained by one
person: there is no fixed response time, and no supported release to
backport fixes to.

## How this file is organized

1. [Trust model](#trust-model): what is trusted and what is not.
2. [Principles](#principles-proposed-follow-from-d31).
3. [Attacks and planned defenses](#attacks-and-planned-defenses): the
   register of attacks by category (A memory, B programs on the kernel,
   C between programs, D files and supply chain, E hardware), each with
   its status and the tests that attack it.
4. One section per milestone, in the order MiniOS was built (see
   [Milestones](#milestones)), each with a table of attacks, defenses,
   status and tests, then its known gaps.
5. Background: the GPU and DMA path, moving to a normal machine, coding
   rules.

A test (`minios-host/tests/security_doc.rs`) checks that every row marked
tested names tests that exist.

## Trust model

Modelled on Firecracker's threat containment: what is trusted, what is
not, and the boundary that contains it. How each boundary works is in the
[architecture overview](docs/architecture.md) and the subsystem documents.

| Component | Trusted? | Boundary that contains it |
|---|---|---|
| Programs, including the shell and the file system | **No.** Assumed malicious (D36) | User mode, a private address space, tickets, checked requests |
| Disk contents (SD card, PC disk, memory disk) | **No** | Parsed only by the file system program; partition tables checked by the kernel |
| Devices that can copy memory (PC) | **No** | The IOMMU, with every device blocked but the disk (D114, D131) |
| Firmware tables (ACPI) | **No** | Bounds-checked parser over read-only mappings (D130) |
| Typed input | **No** | Only the shell can read it (D94); control bytes filtered |
| The loader's handover | Checked, then believed | Ranges validated before use (D111) |
| Firmware (UEFI, the Pi's GPU firmware) | **Yes**, unavoidably | Secure Boot on the PC limits which loader it starts (D116). On the Pi it cannot be contained (D38) |
| The kernel, the scheduler core, the loader | **Yes** | Kept small; `unsafe` confined to listed files (D47) |
| The hardware (processor, memory, buses) | **Yes** | Physical attacks are out of scope (E5) |

## Milestones

Each milestone below has its own section, in the order it was built.

| Milestone | Done | What it built | Section |
|---|---|---|---|
| B0 | 2026-12-20 | Split into `minios-core` (no `std`, no `unsafe`), `minios-host` and `kernel` | — |
| B1 | 2026-12-20 | Boot on the Pi: EL2 to EL1, serial output, other cores parked, fail closed | [Boot](#boot-b1) |
| B2 | 2026-12-20 | Exception vectors, crash reports, the 10 ms tick, serial input | [Interrupts and faults](#interrupts-and-faults-b2) |
| B3 | 2026-12-20 | Frames, kernel heap, page tables with W^X, guard pages | [Kernel memory](#kernel-memory-b3) |
| B4 | 2026-12-20 | Kernel threads scheduled by the core's CFS | [Threads](#threads-b4) |
| B5a | 2026-12-20 | Untrusted programs at EL0, each in its own randomized address space; the window | [Programs](#programs-b5a) |
| B5b | 2026-12-20 | Tickets; programs starting programs with part of what they hold | [Tickets](#tickets-b5b) |
| B6a | 2026-12-21 | Talking points; the file system as a program; folder tickets; programs in Rust, through a strict ELF loader | [Files and talking](#files-and-talking-between-programs-b6a) |
| B6b | 2026-12-21 | The SD card, read by a small polled driver | [The SD card](#the-sd-card-b6b) |
| B7 | 2026-12-22 | The shell and its commands, each given only what its line names | [The shell](#the-shell-b7) |
| B8 | 2026-12-28 | Every defense attacked again; ways to hog the machine closed; this file checked by a test | [Hardening](#hardening-b8) |
| B9a | 2026-12-28 | The same kernel on an x86-64 PC, through its own UEFI loader | [The PC](#the-pc-b9a) |
| B9b | 2026-12-29 | Programs, screen and keyboard on the PC; the door | [Programs, screen and keyboard on the PC](#programs-screen-and-keyboard-on-the-pc-b9b) |
| B9c | 2026-12-30 | The PC's disk behind its IOMMU; Secure Boot | [The PC's disk, IOMMU and Secure Boot](#the-pcs-disk-iommu-and-secure-boot-b9c) |

An audit after B9b and its fixes are recorded as D125 and in
[docs/history/audit-b9b.md](docs/history/audit-b9b.md).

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
| # | Attack | Planned defense | Where | Status | Tests |
|---|---|---|---|---|---|
| A1 | Buffer overflow, use-after-free, double free in the kernel | Safe Rust; `unsafe` only in small reviewed modules | All | Partial: `unsafe` only where there is no way without it (D59), all in `arch` and `board`, and counted by a test | `no_new_unsafe_has_crept_in`, `only_the_hardware_modules_may_use_unsafe`, `programs_and_the_disk_reader_forbid_unsafe` |
| A2 | Injecting code and running it | No memory is both writable and executable (W^X) | B3, B5 | Tested for the kernel and for programs (running written memory, the stack, writing code). Program tables are checked against the rule when each program starts | `the_kernel_cannot_change_its_code_or_run_its_data`, `hostile_programs_are_ended_and_the_kernel_carries_on`, `program_pages_are_never_writable_and_runnable`, `writable_code_is_refused` |
| A3 | Tricking the kernel into running user memory | User pages never executable by the kernel (PXN) | B3, B5 | Tested: program memory is not in the kernel's view at all (D68). PXN is also set on every program page and link (checked on the Mac) | `the_kernel_cannot_see_program_memory`, `hostile_programs_are_ended_and_the_kernel_carries_on` |
| A4 | Stack overflow into nearby memory | Unmapped guard page under every stack | B3, B4, B5 | Tested for the kernel, including steps larger than the guard page, and for programs | `memory_the_kernel_does_not_need_is_out_of_reach`, `a_crash_in_one_thread_stops_the_machine`, `hostile_programs_are_ended_and_the_kernel_carries_on` |
| A5 | Return/jump-oriented programming (reusing existing code) | Reduced by A1 and address randomization. The Pi 3/4 CPUs have no pointer authentication or branch target checks | B5+ | Planned, partial at best | - |
| A6 | Guessing addresses | Random program layout (ASLR), seeded by the hardware random number generator | B5 | Tested: code, stack and extra memory at a random page in their own gigabyte, about 27 bits each (D72). The generator's quality is not checked | `hostile_programs_are_ended_and_the_kernel_carries_on`, `places_are_spread_out` |
| A7 | Reading leftover data from freed memory | Pages zeroed before they are given to a program | B3, B5 | Tested for the kernel and for programs: wiped when freed, and before first use with junk planted before boot | `kernel_memory_is_wiped_refused_and_big_enough`, `hostile_programs_are_ended_and_the_kernel_carries_on`, `memory_is_wiped_before_first_use_and_on_every_free` |
| A8 | Integer overflow in sizes and addresses | Checked arithmetic on anything untrusted; overflow checks on in release builds | All | Partial: time sums in the core saturate (tested); overflow checks on in release | `a_huge_tick_does_not_crash`, `huge_numbers_do_not_overflow` |

### Attacks from programs on the kernel
| # | Attack | Planned defense | Where | Status | Tests |
|---|---|---|---|---|---|
| B-1 | Bad pointer passed to a syscall | One checked copy path. These CPUs lack PAN, so instead the kernel looks the address up in the program's own records and copies through the window, one page at a time (D68) | B5 | Tested: kernel addresses, null, wrap-around, unmapped pages, the stack gap and ranges running off the end are all refused | `hostile_programs_are_ended_and_the_kernel_carries_on`, `only_program_addresses_make_a_range` |
| B-2 | Changing an argument after it was checked (TOCTOU) | Copy into the kernel once, then check and use only the copy | B5 | Done by design, not attacked: text is copied once. A program has one thread and the processor one core, so nothing of it runs during its request | - |
| B-3 | Malformed syscall arguments | Parsed into typed values at the boundary; fuzzed | B5 | Tested: decoding checked on the Mac; 20,000 random requests per run, twice | `hostile_programs_are_ended_and_the_kernel_carries_on`, `requests_decode`, `bad_requests_are_refused` |
| B-4 | Crashing the kernel through a panic | No panic reachable from user input: return errors, kill only the offender | B4, B5 | Tested: 22 kinds of program crash end only that program, twice per run. Kernel crashes still stop the machine (D48). Code that does not check, including the core, still stops the machine | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| B-5 | Kernel data leaking out (addresses, registers, padding) | Registers cleared on return to user mode; no kernel addresses shown to programs | B2, B5 | Tested: programs start with every register zero, and all registers, flags and the thread pointer survive requests, interrupts and switches to other programs. Programs cannot read the console | `interrupts_leave_every_register_intact`, `hostile_programs_are_ended_and_the_kernel_carries_on` |
| B-6 | Races in the kernel | Clear lock ownership, invariant checks; matters more with multicore | B4 | Partial: shared data sits behind a lock that pauses interrupts, tested with competing threads. One core only | `threads_share_the_processor_and_keep_out_of_each_others_way` |

### Attacks between programs
| # | Attack | Planned defense | Where | Status | Tests |
|---|---|---|---|---|---|
| C1 | Reading or changing another program's memory | Separate page tables per process | B5, B8 | Tested: own page tables and address-space number per program, its tables audited when it starts and after every request for memory: every page must be the frame the kernel recorded for that address, with its part's rules, every table owned and linked once (D125). A program aimed at another's secret, and at its stack, is ended and the secret stays unchanged. Not checked in QEMU: stale translations on real hardware (see B5a) | `hostile_programs_are_ended_and_the_kernel_carries_on`, `the_program_audit_catches_every_broken_table_on_a_pi`, `the_program_audit_catches_every_broken_table_on_a_pc`, `the_program_audit_follows_only_what_it_can` |
| C2 | Gaining privileges | Capabilities (D32): no access that was not handed over | B5 | Tested: printing and starting need tickets; forged, missing and wrong-kind tickets are refused | `hostile_programs_are_ended_and_the_kernel_carries_on`, `numbers_name_tickets_and_nothing_else` |
| C3 | Confused deputy (tricking a privileged program into misusing its access) | Capabilities (D32): the request carries its own access | B5, B7 | Partial: every request names the ticket it uses, and the kernel stamps every message with the caller's ticket number, so the file system acts with the caller's access, never its own (tested). The shell holds both whole-disk tickets and acts for the person typing: it opens only what the line names and hands on only that (D95, tested) | `hostile_programs_are_ended_and_the_kernel_carries_on`, `a_command_gets_its_print_ticket_and_only_what_its_line_names`, `ctrl_c_stops_a_command_and_commands_cannot_reach_the_keyboard` |
| C4 | Child processes inheriting too much | `spawn` lists exactly what the child gets (D34) | B5 | Tested: a started program gets only the tickets chosen and memory lent out of its starter's limit | `hostile_programs_are_ended_and_the_kernel_carries_on`, `only_held_tickets_are_passed_on_and_never_children` |
| C5 | Using up CPU, memory or process slots | Preemption, plus per-process limits | B4, B5 | Partial: thread count and name length capped; no thread or program can keep the processor or run without being charged (tested). Memory limit per program, page tables included (tested). Programs started by programs share their first ancestor's limit (tested with a program that keeps starting copies of itself). Printing is paced per program (D107, tested). Waiting programs take no processor time (tested). With every limit reached at once (254 programs, each with a message waiting) the kernel heap stays at about 55% (tested, D125) | `hostile_programs_are_ended_and_the_kernel_carries_on`, `a_fork_bomb_stops_at_the_default_limit`, `a_flood_prints_at_the_steady_rate`, `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |

### Files, programs and supply chain
| # | Attack | Planned defense | Where | Status | Tests |
|---|---|---|---|---|---|
| D-1 | Malicious program file | Strict ELF loader with bounds checks; rejects writable+executable segments; fuzzed on the Mac | B6, B7 | Partial: the loader (D85) is tested on the Mac with an attack per rule and 50,000 damaged files, and in QEMU with a real program made writable and runnable. Programs still come only from inside the kernel (D96) | `random_damage_never_gets_past_the_rules`, `the_real_programs_pass_and_the_broken_copy_does_not`, `hostile_programs_are_ended_and_the_kernel_carries_on` |
| D-2 | Malicious file system image | Same treatment for the FAT32 parser | B6 | Tested: the reader is tested on the Mac with hand-made traps (chains that loop or leave the disk, lying sizes and headers) and 20,000 damaged disks, and runs outside the kernel. In QEMU, SD cards with damaged partition tables, a random data section and damaged folders change nothing but that card's own file system | `random_damage_never_crashes_the_reader`, `a_chain_that_loops_is_caught`, `the_sd_card_is_read_and_bad_cards_change_nothing_else` |
| D-2b | Malicious or broken SD card | The card's answers are checked, every wait has a time limit, no DMA (D91, D93) | B6 | Partial: the driver is tested on the Mac against a fake card that goes silent, stays busy, reports errors or answers garbage (3,000 random runs); in QEMU with missing and old cards. Real hardware not yet tried | `a_controller_answering_garbage_never_hangs_or_crashes`, `a_card_that_goes_silent_is_given_up_on`, `the_sd_card_is_read_and_bad_cards_change_nothing_else` |
| D-3 | Path tricks such as `../` | Paths resolved in one place, relative to what was granted | B6 | Tested: `..`, `.`, a leading `/` and empty parts are refused; from a folder ticket, nothing outside it can be named | `paths_cannot_climb_or_cheat`, `hostile_programs_are_ended_and_the_kernel_carries_on` |
| D-4 | Tampered or unknown programs | Signed programs (D35) | After B7 | Planned: until then no program comes from outside the kernel (D96). How programs from the card will be approved (a signature library, our own signature code, or a list of fingerprints in the kernel) is undecided | - |
| D-5 | Malicious dependency, or a tampered build | Dependencies kept minimal, versions locked, each one justified in `DECISIONS.md`. Rust version pinned; release builds byte-for-byte reproducible, so anyone can rebuild a release and compare (D135) | All | Partial: core and kernel have no third-party code (D43). Reproducible builds checked by building twice in different folders (`kernel/check-reproducible.sh`, which also catches the version before D135 as different), on macOS only. CI runs it on every push; GitHub's runner built the same four SHA-256 sums as the development Mac, so two machines agree | - |

### Hardware and physical access
| # | Attack | Planned defense | Where | Status | Tests |
|---|---|---|---|---|---|
| E1 | Spectre-type CPU leaks | The Pi 4's CPU is affected by several variants; the Pi 3B's simpler CPU is reported not to be. Mitigations to be studied | B5+ | Gap for now | - |
| E2 | Swapping or editing the SD card, or the PC's loader | Signed boot (D35). On the PC: UEFI Secure Boot with MiniOS's own key, covering the loader, the kernel and every program (D116, D128). On the Pi: the Pi 4 offers it; the Pi 3B has no equivalent we can rely on | B9c | Tested on the PC (B9c, with a per-machine test key); gap on the Pi | `secure_boot_starts_only_a_loader_signed_with_the_enrolled_key` |
| E3 | Stealing the SD card to read its data | Encrypted storage | Later | Gap | - |
| E4a | A program using the GPU or a DMA device to reach memory it was not given | Every route closed to programs (D38, below) | B3, B5 | Partial: the kernel maps only the device pages it uses, and touching the DMA controller faults (tested). Programs get no device pages at all: their tables are checked to hold only program memory. The GPU mailbox shares a page with the interrupt controller, so the kernel itself could reach it | `memory_the_kernel_does_not_need_is_out_of_reach`, `hostile_programs_are_ended_and_the_kernel_carries_on` |
| E4c | A device on a PC copying memory it was not given (DMA attacks, e.g. through Thunderbolt), or faking interrupts | The IOMMU, required for the disk (D114): every device blocked but the disk, which reaches two pages; interrupts filtered (D127, D131, D132) | B9c | Tested in QEMU, with gaps (see B9c below) | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| E4b | The GPU firmware itself being malicious or buggy | Cannot be prevented on the Pi. Smallest firmware, replaced only through signed boot on a Pi 4 | Later | Gap on the Pi, reduced only | - |
| E5 | Physical attacks (bus probing, fault injection, power analysis) | Proposed out of scope | - | Gap | - |

## Boot (B1)

Each was attacked by a test, and the test was seen to fail with the defense
removed. All of this has run in QEMU only, not yet on a real Pi.

| Attack or fault | Defense | Tests |
|---|---|---|
| Other cores sent into the kernel | They stop before touching any memory | `other_cores_sent_into_the_kernel_stop_and_do_not_disturb_core_0` |
| Started at an unexpected privilege level | Refuses to boot | `all_cores_stop_when_booted_at_an_unexpected_privilege_level` |
| Started on the wrong board | Stops before touching hardware | `a_kernel_for_the_wrong_board_stops_silently` |
| Kernel crash used to retry an attack | Stops for good, no reboot (D48) | `a_crash_prints_the_error_and_stops_for_good` |
| Floating point used in the kernel | The processor refuses it (D44) | `faults_are_reported_and_stop_the_kernel` |
| Debug exit left in a real kernel | Does not compile; the finished image is also scanned (D49) | `a_release_kernel_with_test_features_does_not_compile`, `the_release_kernel_boots_on_a_pi_3_into_the_shell` |

## Interrupts and faults (B2)

| Attack or fault | Defense | Tests |
|---|---|---|
| Kernel uses a bad address or a destroyed stack | Reported from a separate emergency stack, then stops | `faults_are_reported_and_stop_the_kernel` |
| Crash report helps an attacker | Release builds print only the kind of crash (D52); the finished image is scanned | `release_crash_reports_give_nothing_away` |
| Kernel calls up to EL2 or the firmware at EL3 | Both end in code that stops the core. The processor cannot switch off calls to EL2 here, so they are caught instead | `calling_a_higher_privilege_level_stops_the_core` |
| Constant input (every byte value) | Fixed buffer that drops the extra (D53); bounded work per interrupt and per loop | `a_flood_of_input_cannot_crash_or_stall_the_kernel`, `a_full_buffer_drops_and_counts_new_bytes_and_keeps_the_old` |
| Control codes sent to the watching terminal | Only printable characters are echoed | `typed_keys_echo_but_control_codes_do_not` |
| Typed input left in memory | Wiped from the input buffer once read | `read_bytes_are_wiped`, `a_dropped_line_leaves_no_copy_in_memory` |
| Interrupt handler corrupts the interrupted code | All registers restored, checked by a test | `interrupts_leave_every_register_intact` |

Not tested: an interrupt from an unexpected device, garbled serial input,
and the Pi 4, which has no interrupts yet (D54).

## Kernel memory (B3)

Each was attacked by a test, and the test was seen to fail with the defense
removed.

| Attack or fault | Defense | Tests |
|---|---|---|
| Changing the kernel's code or constants | Read-only | `the_kernel_cannot_change_its_code_or_run_its_data` |
| Running data as code | Not runnable, enforced twice | `the_kernel_cannot_change_its_code_or_run_its_data`, `each_kind_of_access_has_exactly_its_rights` |
| Stack overflow, or running off the heap | Unmapped gap next to each, reported as such | `memory_the_kernel_does_not_need_is_out_of_reach` |
| Using a null or leftover low address | While the kernel runs, the low half shows an empty, read-only table | `memory_the_kernel_does_not_need_is_out_of_reach` |
| Reaching devices the kernel does not use | Not mapped | `memory_the_kernel_does_not_need_is_out_of_reach` |
| Finding secrets in reused memory | Wiped when freed | `kernel_memory_is_wiped_refused_and_big_enough` |
| Asking for more memory than exists | Refused | `kernel_memory_is_wiped_refused_and_big_enough` |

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

| Attack or fault | Defense | Tests |
|---|---|---|
| Never giving up the processor | The timer takes it away | `threads_share_the_processor_and_keep_out_of_each_others_way` |
| Cheating the scheduler by leaving just before each tick | Every turn is charged | `threads_share_the_processor_and_keep_out_of_each_others_way` |
| Seeing or changing another thread's registers | All saved and restored | `threads_share_the_processor_and_keep_out_of_each_others_way` |
| Overflowing into another thread's stack | Unmapped gap below every stack | `a_crash_in_one_thread_stops_the_machine` |
| Finding secrets on an ended thread's stack | Wiped | `threads_share_the_processor_and_keep_out_of_each_others_way` |
| Using an old handle to reach a newer thread | Handles are never reused | `an_old_handle_never_reaches_the_next_thread` |
| A crash that leaves damaged data behind | The whole machine stops (D63) | `a_crash_in_one_thread_stops_the_machine` |

Starting too many threads is also refused (tested, not by removing it).

Known gap: kernel threads share all kernel memory and trust each other. That
is why programs are not kernel threads but run at EL0 (B5).

## Programs (B5a)

Each was attacked by a hostile program, in two rounds per run, and the test
was seen to fail with the defense removed (see `EXPERIMENTS.md`).

| Attack | Defense | Tests |
|---|---|---|
| Reading, writing or running kernel memory | Not open to programs. The program is ended | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Using memory it was not given, including null | Not mapped. Ended | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Changing its own code, running its data or stack | Code read-only, data never runnable. Ended | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Running off its stack | Unmapped page below it. Ended | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Pausing interrupts to keep the processor | Forbidden instruction. Ended; the timer takes the processor anyway | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Reading system registers, changing page tables, calling EL2 or EL3, returning to the kernel, waiting for interrupts, cache instructions | Forbidden. Ended | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Reading the clock or cycle counter for timing attacks | Switched off for programs. Ended | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Floating point, breakpoints, misaligned jumps | Ended | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Bad requests and bad addresses in requests | Refused with an error, and the program goes on (D67) | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| 20,000 random requests | All survived | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Kernel values left in registers | Every register set from the program's own saved values | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Taking all memory | Limit per program, page tables included (D69) | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Finding old data in new memory | Wiped before first use and when freed | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Predicting where things are | Random places (D70) | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Passing for the kernel, or sending control codes to the terminal | Every line tagged with the program's name; control codes replaced | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| A kernel bug reading program memory | Not in the kernel's view: only one page at a time, through the window (D68) | `the_kernel_cannot_see_program_memory` |
| A program that never stops | Shares the processor like any thread; the kernel kept running | `hostile_programs_are_ended_and_the_kernel_carries_on` |

Known gaps:
- **Not checked in QEMU:** that the processor forgets a finished program's
  translations before its address-space number is reused. QEMU does not
  keep stale translations the way real hardware can, so removing that step
  went unnoticed (see `EXPERIMENTS.md`). It needs real hardware to test.
- **Not checked in QEMU:** that the processor sees a program's new page
  table entries before it runs the program. A barrier now makes sure of it
  (D125, found in the audit), but QEMU behaves the same without it.
- A program can still time things by counting its own loop.
- Debug builds show where a program failed, including its addresses. Release
  builds do not (D52).
- If a request for memory fails halfway, the pages already added stay with
  the program and count against its limit.
- The kernel memory a program costs outside its pages (about 500 bytes of
  records, 16 to 32 bytes of heap for each page it holds, and a thread
  stack that stays with its slot) is not counted against its limit. The
  heap is not budgeted either; instead a boot test fills every limit at
  once and checks the heap stays under three quarters (D125). It peaks at
  about 560 to 575 KB of 1 MB.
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

| Attack | Defense | Tests |
|---|---|---|
| Printing without the print ticket | Refused (D73) | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Making up a ticket number, or using one of the wrong kind | Refused: tickets live in the kernel, and the program only names a slot | `hostile_programs_are_ended_and_the_kernel_carries_on`, `numbers_name_tickets_and_nothing_else` |
| Starting a program without a start ticket, or a program it has no ticket for | Refused (D78) | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Handing a program more tickets than it holds, or handing over a ticket for a program it started | Refused (D74) | `hostile_programs_are_ended_and_the_kernel_carries_on`, `only_held_tickets_are_passed_on_and_never_children` |
| Giving a started program more memory than it has | Refused: the memory is lent out of its own limit (D79) | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| A program that keeps starting copies of itself | Stops at the first one's limit | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Leaving programs running after it ends | Everything it started is stopped first (D76) | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Waiting twice, or for a program it did not start | Refused (D77) | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Losing memory by starting and waiting many times | Every loan is paid back (tested with 20 in a row) | `hostile_programs_are_ended_and_the_kernel_carries_on` |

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

| Attack | Defense | Tests |
|---|---|---|
| Reading outside the folder it was given, with `..`, `/`, `.` or empty parts | Refused before the disk is read (D81, D88) | `hostile_programs_are_ended_and_the_kernel_carries_on`, `paths_cannot_climb_or_cheat` |
| Forging a ticket, or one for another folder or file | Tickets live in the kernel; the number on each is chosen by the file system and stamped by the kernel (D81) | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Using a file ticket as a folder, a folder as a file, or a ticket of the wrong kind | Refused | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Malformed messages: empty, unknown, cut short | Refused; the file system reads only the bytes that arrived | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Messages longer than allowed, or from or into memory it does not have | Refused by the kernel | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Getting the kernel to write into its own code or constants (a way round W^X) | The kernel writes into a program only where the program could write itself | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| An answer bigger than the room the caller gave | Refused, never cut or overrun | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Filling its ticket list with opened files | Refused when full; it can give tickets up | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| A server that answers when nobody asked, sends too much, or takes a message too big for it | Refused; the caller is told | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| A server that crashes while a caller waits | The caller, and every later caller, is told nobody serves the point (D86) | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| A booby-trapped disk | The reader checks every number, bounds every chain, and runs as a program: at worst it crashes alone | `random_damage_never_crashes_the_reader`, `a_chain_that_loops_is_caught` |
| A program file with writable code, fix-ups into code, libraries, or parts out of bounds | Refused by the loader before any memory is used (D85) | `writable_code_is_refused`, `random_damage_never_gets_past_the_rules`, `hostile_programs_are_ended_and_the_kernel_carries_on` |

Known gaps:
- ~~**A server can keep a caller waiting forever** by never answering.~~
  Fixed in B8: every call names how long it waits (D106). A caller that
  chooses "for ever" can still be kept waiting; the shell and its commands
  never choose that.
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
- **Folder tickets assume a well-formed disk.** A folder ticket is checked
  by the folder's first cluster. On a damaged or crafted disk, two folders
  could share clusters, and a ticket for one would then reach the other.
  The disk is not checked for this when it is mounted (found in the audit,
  D125).
- ~~**Kernel stack depth is not measured by any test.**~~ Measured in B8:
  every ended thread's deepest point is recorded, and the hostile test fails
  if any passes half of its 32 KB. It found that unoptimized test kernels
  reached 22 to 28 KB, so test kernels are now optimized like the real one
  (D108): about 8 KB.

## The SD card (B6b)

Attacked by hostile programs in QEMU (two at once, sharing the card), by
booby-trapped card images in QEMU, and on the Mac with a fake card. Each
defense was also removed to see a test fail (see `EXPERIMENTS.md`).

| Attack | Defense | Tests |
|---|---|---|
| Reading the boot files, or any block outside the data section | The disk ticket covers the data section only; block numbers count from its start and are checked against its end before the card is asked, so no number wraps round to another section (D90) | `hostile_programs_are_ended_and_the_kernel_carries_on`, `blocks_past_the_end_are_refused_without_asking_the_card` |
| A partition table that points the data section at the boot files, past the end of the card, or over another section | Refused; the card is not used, and the memory disk works as before | `bad_tables_are_refused`, `random_tables_never_give_a_section_outside_the_rules`, `the_sd_card_is_read_and_bad_cards_change_nothing_else` |
| A card that never answers, stays busy, or stops in the middle of a read | Every wait has a time limit; the read fails and other threads keep running meanwhile (D91) | `a_card_that_goes_silent_is_given_up_on`, `a_controller_stuck_busy_is_given_up_on` |
| A card that answers garbage or reports errors | Every answer is checked; the command and data lines are reset and the read fails (D93) | `answers_that_make_no_sense_are_refused`, `a_controller_answering_garbage_never_hangs_or_crashes` |
| A damaged file system on the card | Read by the card's own copy of the file-system program: at worst that copy fails alone (D89) | `the_sd_card_is_read_and_bad_cards_change_nothing_else` |
| Getting the controller to copy memory itself (DMA) | Never turned on: the driver cannot name the DMA address registers, and the DMA bit is cleared both in the driver and where the register is written (D84) | `a_good_card_starts_and_reads`, `a_controller_answering_garbage_never_hangs_or_crashes` |
| Two programs reading the card at once | One at a time; the other waits, letting other threads run | `hostile_programs_are_ended_and_the_kernel_carries_on` |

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

| Attack | Defense | Tests |
|---|---|---|
| A program reading what is typed (a keylogger) | Only the holder of the keyboard ticket can read keys. The kernel gives it to the shell alone, and it can be neither passed on nor dropped (D94) | `ctrl_c_stops_a_command_and_commands_cannot_reach_the_keyboard`, `the_keyboard_stays_and_the_program_list_travels` |
| A program printing as if it were the shell or the kernel | Showing text untagged also needs the keyboard ticket; everything else printed is still tagged with its program's name | `ctrl_c_stops_a_command_and_commands_cannot_reach_the_keyboard` |
| A command reaching more than its line names | The shell opens exactly the folder or file named and gives the command that ticket and its print ticket, nothing else; `ps` gets only the program list (D95) | `a_command_gets_its_print_ticket_and_only_what_its_line_names`, `ctrl_c_stops_a_command_and_commands_cannot_reach_the_keyboard` |
| Typed escape codes, or a program, sending control sequences to the terminal | The shell drops escape sequences and control keys; the kernel turns anything but printable text, new line and backspace into `?` before showing it | `control_codes_and_escape_sequences_never_reach_the_line`, `shown_text_cannot_carry_control_sequences`, `typed_keys_echo_but_control_codes_do_not` |
| A command that never ends | Ctrl-C stops it at once, wherever it is, and its own programs end with it (D98) | `ctrl_c_stops_a_command_and_commands_cannot_reach_the_keyboard` |
| One program stopping another's command | Stopping needs the child ticket, which only the starter holds | `ctrl_c_stops_a_command_and_commands_cannot_reach_the_keyboard` |
| Learning addresses from `ps` | The program list carries a number, a state, a memory limit, processor time and a name, and no address (D97) | `the_release_kernel_boots_on_a_pi_3_into_the_shell` |
| Seeing the program list at all | Needs its own ticket, which only the shell, and through it `ps`, holds | `ctrl_c_stops_a_command_and_commands_cannot_reach_the_keyboard` |
| A shell that crashes, or crashes as soon as it starts | A fresh shell with fresh tickets, at most three times a minute; then the kernel says so and stops trying (D99) | `the_real_shell_is_restarted_three_times_then_given_up_on`, `hostile_programs_are_ended_and_the_kernel_carries_on` |
| A very long line, or a long text for a command | Lines stop at 128 characters; a command's text is at most 256 bytes, checked by the kernel | `lines_stop_at_their_limit`, `shell_requests_decode` |
| A flood of input | The input buffer drops and counts what it cannot hold; the shell carries on afterwards | `a_flood_of_input_cannot_crash_or_stall_the_kernel` |

Known gaps:
- **No login.** Whoever reaches the serial port is the user, with every
  ticket the shell holds.
- The shell itself can show untagged text, so a bug in it could print
  something that looks like a kernel line. Control codes are still removed.
- ~~The restart limit is tested with a stand-in program that crashes.~~
  Since B8 the real shell, started without its keyboard ticket, ends at
  once and is restarted three times, then given up on. It ends rather than
  crashes; the keeper treats both the same.
- ~~During a flood, input interrupts take nearly all of the processor.~~
  Fixed in B8: when the input buffer is full, input interrupts are held off
  until the reader makes room, and the input waits in the port. In QEMU
  nothing is dropped any more. A real port holds only 16 bytes, so there the
  rest is lost, and counted.
- `ps` shows every program's processor time, which says a little about what
  other programs are doing. Only `ps` gets the list.
- ~~Waiting is still done by checking every 10 ms.~~ Fixed in B8: waiting
  programs are woken when what they wait for happens, and use no processor
  time meanwhile (tested with `ps`). The shell still checks for Ctrl-C every
  20 ms while a command runs.
- Keys typed while a command runs are dropped, except Ctrl-C. A password
  typed then is lost, not leaked.
- ~~No test checks that typed keys are gone.~~ Since B8 a test kernel scans
  all memory in use for a typed marker: found while it is on the line, gone
  after Ctrl-C. Not covered: processor registers, the serial port's own
  buffer, and a line run as a command (its text is passed on and printed).
- A command's text comes from the person typing and is passed as it is;
  each command must treat it as untrusted.

## Hardening (B8)

Every defense above was attacked again, and the attacks that got through,
or that could slow everything down, were closed (D101 to D108). Each
defense was also removed to see a test fail (see `EXPERIMENTS.md`).

| Attack | Defense | Tests |
|---|---|---|
| Idle programs checking in a loop, using the processor and showing in `ps` | A waiting program is woken by what it waits for: a message, an answer, its server ending, a program it started ending, being stopped, or keys arriving (D101) | `the_release_kernel_boots_on_a_pi_3_into_the_shell`, `hostile_programs_are_ended_and_the_kernel_carries_on` |
| A program that must end while it waits for ever | Ending it wakes it; a program asleep for ever ends with its starter at once | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| A server that never answers, keeping its caller (even the shell) waiting | Every call names how long it waits; then the caller is told and goes on (D106). The shell waits 5 s for a file system | `hostile_programs_are_ended_and_the_kernel_carries_on`, `ctrl_c_stops_a_command_and_commands_cannot_reach_the_keyboard` |
| A late answer taken for the answer to a later call | Every call is numbered; an answer goes only to the call it was for | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Printing without end, burying other lines and holding the console | Each program may print 8 KB at once, then 4 KB a second; past that it waits, and others print in between (D107) | `hostile_programs_are_ended_and_the_kernel_carries_on`, `a_flood_prints_at_the_steady_rate`, `the_allowance_refills_at_the_steady_rate_and_no_further` |
| A flood of input starving everything else | Input is held at the port while the buffer is full | `a_flood_of_input_cannot_crash_or_stall_the_kernel`, `room_shrinks_as_it_fills_and_grows_as_it_is_read` |
| One program aiming at another's memory | Nothing of another program is in its view: it is ended, and the other's secret is unchanged | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| Long chains of requests: opening, passing on, dropping and using tickets again, calls that give up, starts and stops | Every answer matches the rules, checked against a model of what the program holds; 4,000 random steps per run | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| A typed password left somewhere in memory | Wiped from the input buffer, the kernel's copy and the shell's line, and found nowhere in memory in use once the line is dropped | `a_dropped_line_leaves_no_copy_in_memory` |
| A deep request path running a kernel stack into its guard page | The deepest point of every stack is measured; no stack may pass half its room | `hostile_programs_are_ended_and_the_kernel_carries_on` |
| A defense still called tested after its test is gone | Every defense here names its tests, and a test checks they exist (D104) | `every_tested_defense_names_tests_that_exist`, `the_check_finds_tests_and_catches_missing_ones` |

Reviewed in B8, read as an attacker would: every `unsafe` block and every
request handler. One weakness was found and fixed: the waiting key reader
was cleared without checking who it was, which could have left a new shell
never woken if two keyboard holders ever overlapped (only one can today).

Known gaps:
- **No guided fuzzer yet.** The disk reader, program loader, request
  decoder and line editor are fuzzed with random input only. A guided
  fuzzer on the Mac (`cargo-fuzz`) is undecided (D102).
- The printing allowance is per program: a program that starts others gives
  each its own. Starting needs a start ticket and memory, so the number is
  bounded.
- A program that waits for an answer "for ever" can still be kept waiting
  by its server; that is its choice.
- The random chains run 4,000 steps with one seed per run (printed, so a
  failing run can be repeated). They do not take two programs' requests
  apart in time.
- Stack depth is measured as the lowest word that is not zero, so it can
  read a few words short; the thread that asks is not counted.
- One more `unsafe` block, in test builds only: the memory scan reads
  kernel memory by address.

## The PC (B9a)

The same kernel now also starts on an x86-64 PC (D110), in QEMU, through our
own UEFI loader (D111). In B9a: printing, faults, memory, threads, typed
input. Programs, screen and keyboard came in B9b (below); the disk, the
IOMMU and Secure Boot come in B9c.

| Attack | Defense | Status | Tests |
|---|---|---|---|
| Running on a processor that cannot keep data from running, or keep the kernel out of program memory | The kernel checks for NX, SMEP, SMAP and hardware random numbers first and refuses to start without them, saying why (D115) | Tested with QEMU processors that lack each one | `a_pc_without_the_protections_minios_needs_is_refused` |
| The kernel running or touching program memory by mistake | SMEP and SMAP on, before anything else | Tested since B9b: the kernel's attempts to read program memory and the program that switches SMAP off are both stopped | `boot_leaves_the_pc_processor_in_the_promised_state`, `the_pc_kernel_cannot_see_program_memory`, `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| Writing kernel code, running kernel data | The same page rules as on the Pi, in the PC's format, audited at every boot; the kernel also obeys read-only pages (WP) | Tested; both formats also checked on the Mac | `the_pc_kernel_cannot_change_its_code_or_run_its_data`, `each_kind_of_access_has_exactly_its_rights_on_a_pc`, `the_audit_notices_broken_rules_on_a_pc` |
| Running off a stack, or past the heap | Guard pages, and an emergency stack for faults that come with a broken stack: on a PC, running off a stack shows as a fault while handling a fault | Tested, kernel stack, thread stack and heap | `running_off_a_pc_stack_or_heap_is_caught`, `pc_faults_are_reported_and_stop_the_kernel` |
| Leftovers from the firmware or an earlier system handed out | Frames wiped before first use and when freed | Tested with junk planted before boot and the firmware's own leftovers | `pc_kernel_memory_is_wiped_refused_and_big_enough` |
| Crash reports giving away addresses | Release builds say only what kind of crash | Tested | `release_crash_reports_on_a_pc_give_nothing_away` |
| Interrupts corrupting a thread's registers, threads disturbing each other | Every register an interrupt may change is saved; threads switch only on the scheduler core's decision | Tested | `pc_interrupts_leave_every_register_intact`, `pc_threads_share_the_processor_and_keep_out_of_each_others_way` |
| A flood of typed input | Bounded work per interrupt; input held while the buffer is full | Tested: nothing lost, the kernel keeps up. In QEMU neither the hold nor asking again for leftover input is needed to pass (removing each changed nothing); kept for real serial chips | `a_flood_of_input_cannot_stall_the_pc_kernel` |
| A tampered or malformed kernel file | The loader checks every part before copying it, refuses anything that would need fixing up after loading or lands outside 1 to 8 MB, and the kernel checks the loader's memory list | Tested on the Mac | `a_bad_kernel_is_refused`, `a_broken_handover_is_refused` |
| Leftover processor features programs could use against the kernel | Floating point and vector units off, programs cannot read the cycle counter or performance counters, nor where the kernel's tables are (UMIP, when present) | Tested since B9b: programs that try each one are ended | `boot_leaves_the_pc_processor_in_the_promised_state`, `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| `unsafe` spreading in the loader | Denied in the loader except its one firmware module | Tested | `the_loader_keeps_unsafe_to_its_firmware_module` |

Known gaps:
- **No return-address protection (CET) yet.** QEMU's processor does not
  have it, so it could not be tested; D115 says to use it when present.
- The cycle counter is used as the clock without checking that its speed
  is constant ("invariant"). QEMU's does not say it is; on very old PCs
  time could drift.
- The interrupt controllers are assumed at their usual addresses (checked
  for the local one) and in their classic mode; a PC whose firmware turned
  on the newer mode (x2APIC) is refused. Reading the firmware's tables
  (ACPI) comes with the IOMMU in B9c.
- Other processor cores are left where the firmware parked them; no test
  sends them into the kernel yet, as on the Pi.
- The loader's temporary page tables and the handover page stay reserved
  for good (about 30 KB).
- Not tried on a real PC or a VM other than QEMU (D117).

## Programs, screen and keyboard on the PC (B9b)

Programs now run on the PC at ring 3, with the same tickets, files and
shell as on the Pi. Requests use a software interrupt (D120). While a
program runs, its page tables hold only "the door": the code that takes
the processor from a program into the kernel and back, and the few
processor tables that code needs (D121). Everything else of the kernel is
not there at all, so neither the program nor the processor's guesses on
its behalf can reach it.

| Attack | Defense | Status | Tests |
|---|---|---|---|
| A program reading, writing or running kernel memory | Not in its page tables at all: each program's tables hold only the door, kernel-only (D121). The kernel's pages are no longer kept across a switch of page tables (no global pages) | Tested: each program's tables are audited when it starts and after every request for memory: the top table holds only the program's own table and the door, and every page is the exact frame the kernel recorded for that address, with its part's rules (D125). The boot tests run programs, so the audit runs at every boot that starts one; reads of the door and beyond it are stopped | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on`, `boot_leaves_the_pc_processor_in_the_promised_state`, `program_pages_on_a_pc_are_never_writable_and_runnable`, `the_program_audit_catches_every_broken_table_on_a_pc` |
| Reading kernel memory through the processor's guesses (Meltdown) | The same: what is not in the tables cannot be guessed at. Only the door is, and it holds no secrets | Partial: the tables are checked, the leak itself cannot be tried in QEMU, which does not guess ahead | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| A program using instructions only the kernel may use | Ring 3: port I/O, control and model registers, the descriptor tables, interrupts off, halting, cache flushes, the cycle counter, vector registers all refused, and the program ended | Tested, one hostile program each (one exception below) | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| A program entering the kernel anywhere but its one door | Only the request interrupt (`int 0x80`) may be raised by a program; every other entry, far jumps and calls into kernel code are refused | Tested | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| A program switching SMAP off for the kernel (the AC flag) | Each entry clears AC before anything else; the kernel stops if AC is ever found set after a program; the flags a program may keep are masked on every return to it | Tested: removing the clearing makes the attack suite fail | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| A program stepping through code one instruction at a time (the trap flag) | The processor clears the flag on every entry to the kernel; a program that sets it for itself is ended at its next instruction | Tested. The mask on the way back is a second guard, not tested on its own: with it removed, the suite still passes | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| A program planting segment values for the kernel to use | The kernel never uses segment bases and never swaps them (`swapgs`); they are zeroed on every entry to a program | Partial: a program trying `swapgs` is ended; no program plants values first | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| A program's registers left on the door's stack, which every program's tables hold | They are copied out and the stack wiped before the kernel goes on | Tested: the attack suite checks the stack is clean after every program has run; removing the wipe makes it fail | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| A program reading the screen, or drawing on it | Screen memory is mapped for the kernel only, never into a program (D123) | Tested: the door check above covers every program's tables | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| A screen from the firmware placed over memory the kernel or programs use | The loader passes what the firmware says; the kernel checks it is page-aligned, big enough for its size, above all RAM and clear of every free range before mapping it; every pixel written is checked to lie on the screen | Tested on the Mac | `a_screen_is_checked_before_use`, `a_broken_handover_is_refused` |
| A typed line kept in kernel memory by the screen | The screen keeps no copy of what it shows, only where its cursor is: it scrolls by moving its own pixels, and the cursor is drawn by turning pixels around (D124) | Tested: with a letter grid, as first built, the dropped-line scan found the line in the kernel's heap; now it finds it nowhere | `a_dropped_line_leaves_no_copy_in_pc_memory`, `a_release_pc_is_typed_on_at_its_keyboard_and_shows_it_on_screen` |
| Someone at the serial port typing into a release build | Release builds read only the keyboard; test builds read the serial line too (D122) | Tested | `a_release_pc_is_typed_on_at_its_keyboard_and_shows_it_on_screen` |
| A command reading what is typed | As on the Pi: one input, readable only with the keyboard ticket, which only the shell holds | Tested | `ctrl_c_stops_a_command_on_a_pc_and_commands_cannot_reach_the_keyboard` |
| A stuck, missing or flooding keyboard controller hanging the kernel | Every wait on the controller is bounded; at most 32 key codes per interrupt; with the input full, the controller keeps the next key and sends no more interrupts until there is room. Since B9c, a line that interrupts too often is polled instead (D132) | Partial: a missing controller is tested, and a flood on the serial line (B9c); a flood of keys is not | `a_pc_without_a_ps2_keyboard_is_used_over_serial`, `a_flood_of_input_is_polled_and_the_pc_carries_on` |
| Odd key codes turned into control bytes the shell does not expect | The translator only ever gives printable letters, Enter, Backspace, and Ctrl with a letter | Tested on the Mac with every code | `keys_that_type_nothing` |

Known gaps:
- **Spectre-type leaks are not defended (D121).** The door keeps kernel
  memory out of a program's reach, but the kernel itself takes no steps
  against a program steering its guesses while it handles a request.
- **Cache flushes from programs (`wbinvd`, `invd`) are not refused in
  QEMU**, which does not check them at ring 3. Real processors refuse them;
  the hostile program that tries is expected to end normally in QEMU, so
  this defense is untested.
- **Under a real hypervisor, `vmcall` from a program is answered by the
  hypervisor** (KVM refuses it and returns to the program) instead of
  ending it. Not a way in, but the test's expectation holds only in QEMU.
- **Many real laptops have no PS/2 keyboard controller**, only USB, unless
  the firmware imitates one. Such a PC is used over the serial line until
  a USB keyboard driver exists (B9c or later).
- The screen's size and layout come from the firmware and are believed
  once checked as above. The firmware is trusted anyway (D38).
- What is typed stays visible on the screen until it scrolls away, as on
  any terminal; the shell does not hide what is typed.
- Drawing and scrolling run with interrupts off, as all console output
  does. With the screen on, the longest wait for the processor in the
  attack suite went from 59 to 80 ms in QEMU (the limit is 1 s).
- No PCID: every request and every interrupt from a program empties the
  processor's address cache. A speed cost, not measured.
- The door's processor tables (GDT, IDT, TSS) can be read by the
  processor's guesses, as on Linux. They hold addresses inside the door,
  which reveal nothing because MiniOS does not move the kernel around.

## The PC's disk, IOMMU and Secure Boot (B9c)

The PC reads its own disk (D113, D126): a GPT disk with the firmware's
boot partition and MiniOS's partition. The disk is turned on only behind
an Intel IOMMU (D114, D127): every device's memory copying is switched off
first, every IOMMU unit is switched on with every device blocked but the
disk, and the disk reaches only its mailbox and its buffer, at addresses
of its own (D131). The IOMMU's interrupt filter lets through only the
keyboard's and the serial port's interrupts, and only from the I/O APIC
(D132). The firmware starts the loader only if it is signed with MiniOS's
key (D116, D128), and the loader carries the kernel and every program.

| Attack | Defense | Status | Tests |
|---|---|---|---|
| A device copying kernel or program memory (a DMA attack) | No disk without an IOMMU; every device but the disk has no IOMMU entry, so all its copying is refused; its own "may copy" switch is off too, which an honest device obeys | Tested in QEMU: its teaching device ("edu"), switched back on as a hostile one would be, is aimed at a kernel frame holding a secret: the write and the read are refused and recorded, and the secret is unchanged | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| The disk (or hostile firmware in it) copying elsewhere | The disk's IOMMU entry maps two pages, at addresses that are not where they really are; nothing else exists for it | Tested: the real disk, told to put a block in a kernel frame, is refused and recorded, the frame unchanged, and the disk still reads afterwards | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| The disk lying about what it delivered, or changing data after it is checked | The buffer is wiped before each read; the amount the disk says it delivered is checked; data is copied out before anything looks at it; the file system treats it as hostile (D-2) | Partial: in the code, but QEMU's disk is honest, so no test makes it lie | - |
| A device faking an interrupt, or posing as the keyboard | The IOMMU's interrupt filter is on with two entries, each checking that the interrupt comes from the I/O APIC; every other interrupt is refused; old-format interrupts are refused, and the driver will not run an IOMMU that lets them through | Partial: a device's own interrupt message posing as the keyboard is refused (wrong sender), and a write naming an empty entry is refused. Two things cannot be tried in QEMU (see gaps) | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| A flood of interrupts from a stuck or hostile input device | Hybrid handling (D132): more than 64 interrupts from one line in one 10 ms tick switch it to polling, once per tick, until a tick finds it quiet | Tested on the serial line in QEMU: the flood is polled, the kernel carries on, and typing works afterwards; nothing is lost | `a_flood_of_input_is_polled_and_the_pc_carries_on`, `a_flood_of_input_cannot_stall_the_pc_kernel` |
| A PC with no IOMMU, or a device no IOMMU watches | The disk stays off and the kernel says why (D114, D131) | Tested in QEMU without an IOMMU. A device outside every unit's watch is tested on the Mac only: QEMU's IOMMU watches every device | `ctrl_c_stops_a_command_on_a_pc_and_commands_cannot_reach_the_keyboard`, `which_unit_watches_a_device` |
| Lying or damaged firmware tables (ACPI) | Read only from the memory the loader lists for them, mapped read-only; signatures, lengths and checksums checked; every structure bounded; limits on units, devices and path steps | Tested on the Mac with each kind of damage and 20,000 randomly damaged tables | `damaged_firmware_tables_are_refused`, `damaged_iommu_tables_are_refused`, `randomly_damaged_firmware_tables_never_crash_the_reader`, `firmware_tables_are_grown_to_pages_and_checked` |
| A damaged or crafted partition table | The GPT reader checks the protective MBR, both checksums, that partitions lie in the usable blocks and overlap nothing, and that there is exactly one MiniOS partition | Tested on the Mac with each kind of damage and 5,000 randomly damaged tables | `broken_gpt_tables_are_refused`, `damaged_gpt_tables_never_give_a_partition_outside_the_disk`, `the_minios_partition_is_found_on_a_good_disk` |
| A program reaching the boot partition (the loader) | Block numbers count from the start of MiniOS's partition; anything past its end is refused (D126) | Tested: reads past the end are refused | `hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on` |
| A tampered loader, kernel or program (a bootkit) | Secure Boot with MiniOS's own key; one signature covers the loader, the kernel and every program (D116, D118, D128) | Tested: the signed loader starts; one with the kernel's own text changed inside, an unsigned one and one signed with another key are all refused by the firmware | `secure_boot_starts_only_a_loader_signed_with_the_enrolled_key` |

Known gaps:
- **The DMA window before the IOMMU is on (to do, D131).** While the
  firmware and the loader run, and until the kernel starts the disk, a
  device can copy memory. The kernel turns the IOMMU on as its first
  device step and says whether the firmware promised to protect that
  window (QEMU's does not).
- **Two filter checks cannot be tried in QEMU.** Its IOMMU lets old-format
  interrupts through once the filter is on (real ones refuse them), and it
  does not know who sent a plain memory write, so it skips the sender
  check for those. Real hardware is needed for both.
- **AMD PCs: no disk (D127).** Only Intel's IOMMU is supported; AMD's comes
  later.
- **Memory firmware reserves for devices (RMRR) is not honoured.** Only the
  disk gets any memory, so a device the firmware expects to keep working
  (for example a USB keyboard imitating a PS/2 one) may stop once the
  IOMMU is on. Not seen in QEMU.
- **The test key is per machine, in `target/`** (D128). Anyone who can
  read that folder can sign a loader this machine's test firmware trusts.
  Keys for real PCs are a later decision.
- Whether QEMU's IOMMU makes the kernel write its tables out of the caches
  (the path for IOMMUs that do not look in them) was not checked, so that
  path may be untested.
- Under QEMU's Secure Boot firmware, which keeps more of the first 32 MB
  for itself, the kernel has 5 MB of its own memory instead of 23 MB. The
  shell runs; the attack suite was not run under Secure Boot.
- Only PCI segment 0 is scanned. Bridges keep their "may copy" switch on,
  as they only pass on what the devices behind them send.
- The GPT backup copy is not read: a damaged primary table is refused, not
  repaired.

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

The kernel uses the protections a machine has and says at boot which ones
are missing, rather than silently running without them. On the PC, NX,
SMEP, SMAP and hardware random numbers are required: without them it
refuses to start (D115, D118).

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
