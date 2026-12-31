# MiniOS experiment log

One entry per milestone: predictions made before running something, the
bug hunt log, and checkpoint answers. See `CLAUDE.md` and the plan for the
process this follows.

## M1 — Topic 1 migration

**Predictions (before the build):**
1. needs to get imported first, or be in the same namespace
2. if they're not public then you won't be able to access that data outside
   that file — like `protected` in Java

**Bug hunt**

- Bugs announced: 1, compile-time, in `src/main.rs`.
- Answer key: `.bughunt/m1.md` (sha256: 1d04f6833adba112dc1ecfb7f1c05e110a28510555839c3dde1360d826c27c7f)

| Bug | Symptom | How narrowed down | Root cause | Hints used |
|---|---|---|---|---|
| 1 | `cargo check` fails: `error[E0432]: unresolved import` at `src/main.rs:5`, on `use crate::ownership::Process;` | First guess was a missing `extern crate` declaration (pre-2018-edition habit); corrected — edition 2024 auto-links a package's own lib crate, no `extern crate` needed. Then tried `use crate::minios::Process;` (mixed `crate::` and the crate name), which still failed for the same underlying reason. | `crate::` always resolves within the *current* crate. `main.rs` is its own binary crate root, separate from the `minios` library crate, so `crate::` there can never reach `ownership` no matter what follows it. Fixing it requires naming the library crate directly. | B1/B2-level nudges (which file, which line), then a conceptual explanation of crate vs. module boundaries |

**Fix:** `use minios::ownership::Process;`

**Checkpoint answers**

1. A package can produce more than one crate: `src/lib.rs` compiles to one library crate (named after `[package] name`, here `minios`), and each of `src/main.rs` / `src/bin/*.rs` compiles to its own separate binary crate with an independent module tree. `crate::` inside a file always means "root of whichever crate this file belongs to" — so it can never reach across from a binary into the library. `main.rs` sees the library only by naming it directly (`minios::...`), the same way it would name any other external dependency; Cargo auto-links a package's own lib crate to its binaries, so no `Cargo.toml` change or `extern crate` was needed (that mechanism predates the 2018 edition).

2. `Process`'s fields and the `ownership` functions were private by default. Once `ownership.rs` became a *separate module* reached from `main.rs` through a crate boundary, `main.rs` could no longer construct a `Process { pid, name }` literal or call functions it couldn't see — private items are only visible within their own module and its descendants. Making the struct, its fields, and the functions `pub` was required for `main.rs`, standing outside that module, to use them at all. Since `main.rs` now actually uses them (via `use minios::ownership::Process;` and the `Process { .. }` literal), the compiler no longer considers them dead code.

## M2 — process table, linked ready queue, simulated manager

Run under the architect track (see `CLAUDE.md`): no predictions or
checkpoint questions, and no bug hunt was run. Two bugs had been planted
in `src/manager.rs` (answer key sha256
`27c5eda1040b98a2b840b91358344c45c5544349cc1f53d427c79e13efb26760`); they
were fixed directly when the track changed. A hunt can still be requested
later.

**Result: `cargo run -- demo table`** (A, B, C, D added; B removed while
queued; A re-queued; dispatch; preempt; C exits; C resumed):

| Step | Queue | Running | Notes |
|---|---|---|---|
| add A, B, C, D | 1, 2, 3, 4 | none | all Ready |
| remove(B) while queued | 1, 3, 4 | none | removed = true |
| resume(A) while queued | 1, 3, 4 | none | rejected (Ready to Ready is illegal) |
| dispatch_next | 3, 4 | A | A is Running |
| preempt | 3, 4, 1 | none | A goes to the back |
| C exits at t=20 | 4, 1 | none | C = Exited(code 0) |
| resume(C) | 4, 1 | none | rejected (Exited is terminal) |

## M3 — schedulers, stats, simulation driver

**Tests: 86 passing at the end of this milestone** (see M4 for the current total)

| Module | Tests |
|---|---|
| cfs | 15 |
| manager | 16 |
| ownership | 8 |
| process | 13 |
| ready_queue | 7 |
| indexed_heap | 7 |
| sim | 6 |
| scheduler (Round Robin) | 5 |
| process_table | 6 |
| stats | 3 |

**`cargo run -- demo sched`**: FIFO, jobs A=30, B=10, C=20 ms, all at t=0.

| Job | CPU | Wait | Turnaround | Response |
|---|---|---|---|---|
| A | 30 | 0 | 30 | 0 |
| B | 10 | 30 | 40 | 30 |
| C | 20 | 40 | 60 | 40 |

Averages: wait 23 ms, turnaround 43 ms, response 23 ms.

**`cargo run -- demo compare`**: jobs A=30, B=10, C=20, D=5 ms, all at t=0,
1 ms ticks, Round Robin slice 10 ms, CFS target latency 20 ms and minimum
slice 2 ms.

| Policy | Avg wait | Avg turnaround | Avg response | Finish | Preemptions |
|---|---|---|---|---|---|
| fifo | 32 ms | 48 ms | 32 ms | 65 ms | 0 |
| round-robin | 27 ms | 43 ms | 15 ms | 65 ms | 3 |
| cfs | 26 ms | 43 ms | 7 ms | 65 ms | 6 |

Reading: the finish time is the same (the CPU is never idle), so the
policies only reorder the work. CFS gives the best response and wait times
and pays for it with the most preemptions. With real processes each
preemption costs two signals, so slice length will start to matter.

**`cargo run -- demo weights`**: three CPU hogs under CFS for 3000 ms.

| Process | Weight | CPU | Share | Weight share |
|---|---|---|---|---|
| nice -5 | 3121 | 2092 ms | 69% | 69.7% |
| nice 0 | 1024 | 684 ms | 22% | 22.9% |
| nice +5 | 335 | 224 ms | 7% | 7.5% |

The three vruntimes ended at 686176, 684000 and 684544 us, within 0.5% of
each other, which is the fairness property CFS aims for.

## M4 — real child processes

**Tests: 116 passing** (104 unit, 12 integration tests in
`tests/real_processes.rs` that run real `worker` processes).

| Module | Tests |
|---|---|
| manager (18 new: 15 with `FakeExecutor`, 3 for failure paths) | 34 |
| cfs | 15 |
| process | 13 |
| ownership | 8 |
| indexed_heap | 7 |
| ready_queue | 7 |
| process_table | 6 |
| sim | 6 |
| scheduler (Round Robin) | 5 |
| stats | 3 |
| real_processes (integration) | 12 |

**`cargo run -- demo real <fifo|rr|cfs>`**: real workers needing 300, 100
and 200 CPU-ms, 10 ms wall-clock ticks (one run each; numbers vary a few
ms between runs):

| Policy | Avg wait | Avg turnaround | Avg response | Preemptions |
|---|---|---|---|---|
| fifo | 290 ms | 499 ms | 290 ms | 0 |
| round-robin (50 ms slice) | 278 ms | 487 ms | 61 ms | 8 |
| cfs | 287 ms | 497 ms | 18 ms | 41 |

Reading: the ordering matches the simulation (CFS has the best response,
the most preemptions; FIFO the worst response). Every worker also pays
about 45 ms to start (spawn plus its self-stop), which is why FIFO's
response times are large: all three are spawned before the first dispatch.
Charged CPU is a few ms above each burst because accounting is by wall time
in 10 ms ticks (D19).

**Ctrl-C test**: SIGINT sent to a live `demo real rr` run at about 450 ms:
the run ended as "Interrupted", all workers were killed and reaped, and no
`worker` process remained.

**Bug ledger** (everything found while building and testing; status at the
end of this milestone):

| # | Bug | Found by | Status |
|---|---|---|---|
| 1 | Planted M2 bug: borrow overlap in `dispatch_next` (compile error) | `cargo check` | Fixed |
| 2 | Planted M2 bug: `preempt` left a stale `running` slot | test | Fixed |
| 3 | vruntime rounded to 0 for heavy processes at 1 ms ticks (integer division) | reasoning before it bit | Fixed (vruntime in virtual microseconds, D15) |
| 4 | My CFS-equals-Round-Robin test assumed a fixed slice; CFS re-divides the period when a process exits | failing test | Test was wrong; rewritten, plus a test of the real behaviour |
| 5 | A worker that finished just before a preempt was recorded as "lost" (no exit code): its exit was reaped inside `stop`, then `resume` signalled a dead pid | flaky integration test, then isolated | Fixed in `OsExecutor`; two regression tests fail without the fix |
| 6 | Driver restarted its timer every step, dropping the time between ticks from a process's accounting | flaky `cpu_ms >= 60` | Fixed (`charged_to_ms`) |
| 7 | Tests used fixed sleeps and tight CPU bounds | flaky tests | Fixed: tests wait for the event (worker becomes a zombie) and allow whole-ms rounding |
| 8 | `preempt` ignored a failed re-queue (`.ok()`), leaving a process Ready but never scheduled again | code review | Fixed: recorded as lost; new invariant I8 (Ready means queued); test fails without the fix |
| 9 | `dispatch_next` silently returned after already popping the process off the queue | code review | Fixed: recorded as lost instead; covered by a test (this one passes with or without the fix; it guards the behaviour, it does not prove the fix) |
| 10 | `OsExecutor` waited for a stop with a blocking `waitpid`, so one worker that never stops would freeze the scheduler | code review | Fixed: bounded wait (default 5 s, configurable); the stuck process is killed; test uses `/bin/sleep` |
| 11 | Compiler warning: unused variable in an existing M2 test | `cargo test` | Fixed |
| 12 | A worker occasionally never started: after its first SIGCONT it slept with 0 CPU time while the manager believed it was running (macOS can lose a SIGCONT that arrives just after the process reported a stop). About 1 in 400-700 spawns on a loaded machine | stress runs; reproduced 8 times in 3000 runs, every time with state `S`, 0:00.00 CPU, and a second SIGCONT waking it at once | Fixed: `OsExecutor::poll_exit` re-sends SIGCONT every tick to a worker that should be running (`nudge`). A deterministic test (a worker stopped behind the executor's back) fails without the fix and passes with it |
| 13 | My new `sleep` test failed whenever several copies ran at once: its `pgrep` matched the other copies' processes (102 false failures in one run) | stress run | Test bug, fixed (unique argument per test process) |
| 14 | A probabilistic "spawn many workers" test I wrote for #12 could not tell the fixed build from the unfixed one (0 failures either way in 3750 spawns) | A/B stress run | Removed; replaced by the deterministic test above |

Process slips (not code): wrong per-module test counts in an earlier
summary (corrected here), a leak-check pattern that also matched macOS
`mdworker` (fixed in `CLAUDE.md`), and CPU-load helpers left running after
a failed cleanup (killed, none remain).

**How #12 was found.** First seen as 3 stalls in 45 runs right after a
build, which suggested Spotlight indexing was starving the workers. Testing
that: Spotlight CPU was near 0% during most stall windows, and the stalls
tracked overall load instead. The stall was then reproduced 8 times in 3000
runs of the two tests that wait for a worker. Each time the worker was
sleeping with 0:00.00 CPU time and re-sending SIGCONT woke it immediately,
which identifies a lost SIGCONT, not starvation. Verification of the fix:
the deterministic test, and 0 failures in 300 full-suite runs with 10 copies
running in parallel (peak load average above 9). The rate of the original
race is too low to prove the fix statistically, so the test that forces the
same state is the real guard.

## B0 — workspace split

**Tests: 122 passing, in debug and release** (84 core unit, 14 host unit, 12
simulator-driven, 12 real processes). The 116 earlier tests all remain; the
zero-slice test now expects an error instead of a panic. The 6 new ones
cover the process cap (3), bad CFS settings, a failed enqueue, and a huge
tick.

`minios-core` and `kernel` build for `aarch64-unknown-none-softfloat`. No
`worker` process was left behind.

## B1 — first boot

**Tests: 132 passing** (the 122 from B0 plus 10 that boot the kernel in
QEMU). Prints "hello from MiniOS" on the emulated Pi 3B and Pi 4.

**Do the tests catch a missing defense?** Each defense was removed in a
scratch copy and the tests run again:

| Removed | Caught |
|---|---|
| Floating point switched off | Yes |
| Extra cores stopped | Yes |
| Privilege level check | Yes |
| Board check | Not at first: the kernel faulted silently anyway. Yes after adding a Pi 3 kernel on a Pi 4 |
| Stop on crash | Yes |
| `unsafe` ban outside hardware modules | Yes |
| Test exit blocked in release | Yes |

Not checked: zeroing of `.bss` (QEMU memory starts as zero, so a test could
not tell), and anything on real hardware.

## B2 — interrupts

**Tests: 141 passing** (4 for the input buffer, 15 that boot the kernel, the
other 122 unchanged).

| # | Found | By | Status |
|---|---|---|---|
| 1 | Constant input stalled the kernel: the main loop read until the buffer was empty, which never happened (2 of 3 runs) | flood test | Fixed: bounded; 5 of 5 runs pass |
| 2 | Calls to EL2 were believed to be switched off. The processor ignores that setting here and they do reach EL2, where they are stopped | test expecting a report | Comment and docs corrected, test added |
| 3 | No test noticed an interrupt handler corrupting a register | breaking it on purpose | Test added, catches it |

Each of these was also broken on purpose and caught: emergency stack,
firmware calls, EL2 vectors, fault reports, timer re-arming, timer speed,
echo filtering, full-buffer check, wiping of read input, release reports.

## B3 — memory

**Tests: 157 passing** (85 core, 15 kernel logic on the Mac, 19 that boot the
kernel, 14 host, 12 simulator-driven, 12 real processes).

The scheduler core now runs inside the kernel: three simulated processes
under CFS finish at 60 ms. A full table of 256 processes with the longest
names uses 109,664 bytes of the 1 MB heap.

Broken on purpose, all caught: heap not wiped on free, frame not wiped on
free, first use not wiped, code writable, data runnable, processor rule
(WXN) off, no stack guard page, heap not zeroed at boot, DMA controller
mapped, low half left on, no name limit. With data marked runnable and the
kernel's own check off, the processor rule alone still stopped it.

`.bss` zeroing, not testable in B1, is now covered by planting junk in memory
before boot.

## B4 — threads

**Tests: 165 passing** (86 core, 20 kernel logic on the Mac, 21 that boot the
kernel, 14 host, 12 simulator-driven, 12 real processes).

CFS on real kernel threads that never give way, after about 5 s:

| Thread | Nice | Weight | Processor time |
|---|---|---|---|
| heavy | -5 | 3121 | 3300 ms |
| normal | 0 | 1024 | 1092 ms |
| light | 5 | 335 | 356 ms |

A thread that leaves 1.5 ms before every tick gets 463 ms against 458 ms for
an honest one. With three threads that never give way, another waits at most
56 ms. (One run each, in QEMU.)

Broken on purpose: 10 defenses. Eight were caught at once. Two were not,
because the tests were too weak, and are caught now: not wiping an ended
stack (the planted secret was overwritten by accident) and no gap between
stacks (the overflow ran through a neighbour before it was noticed).

## B5a — programs

**Tests: 175 passing** (86 core, 28 kernel logic on the Mac, 23 that boot the
kernel, 14 host, 12 simulator-driven, 12 real processes). The full suite
passed twice after the last change below.

The release kernel's demo:

```
[hello] hello from a program
[hello] it got 8 KB more memory and used it
program hello ended: exited with code 0
program intruder ended: touched kernel memory
```

The hostile-program test runs 28 attacking programs, twice, with a program
that never stops running alongside. Every one ended with the expected
reason, or got the expected refusals and went on. The longest any kernel
thread waited for the processor meanwhile was 40 to 69 ms over 8 runs.
Program and kernel memory came back exactly.

Broken on purpose, 13 defenses:

| Defense removed | Result |
|---|---|
| Program memory hidden from the kernel after a program stops | Caught (after the test was fixed, below) |
| Program memory kept out of the kernel's normal view | Caught |
| Every register restored for the program | Caught |
| Bad addresses in requests refused | Caught |
| Wiping before first use | Caught (after the test was fixed, below) |
| Wiping when freed | Caught |
| Memory limit | Caught |
| Control codes in program text replaced | Caught |
| Clock switched off for programs | Caught |
| Cycle counter switched off for programs | Caught |
| Random addresses | Caught |
| Code read-only | Caught, by the processor's own rule (WXN) |
| Forgetting a finished program's translations | **Missed**: QEMU does not keep stale translations. Needs real hardware |

Three of my own mistakes, found this way:
1. The "hidden memory" test looked before the program had ever run, so it
   proved nothing. It now looks after the program has run and stopped.
2. Warming up with 64 programs took the memory that held planted junk, so
   the snoop test saw only clean memory. Snoop now runs first.
3. A mutation that left the assembly unbuildable counted as "caught". Each
   result is now checked for the reason the test failed.

### A freeze found while testing

About 1 boot in 40, the machine froze. The cause: the demo now started
programs before printing "ready" from the idle loop. If the timer cut that
line short, the idle loop held the printing flag, and every thread that
wanted to print waited for it by giving way to another thread. The idle loop
only gets the processor when no thread wants it, so it never got back.

Fix: the demo runs in its own thread, and the idle loop never waits to
print. Shown with a line long enough to be cut short almost every time:

| Kernel | Boots that froze |
|---|---|
| Old behaviour | 9 of 20 |
| Fixed | 0 of 20 |

Also fixed: a B4 test filled every thread slot with threads that napped for
300 ms, which a busy Mac could outlast. They now wait for a signal instead.

Seen once, not investigated: the Part 1 test that a heavier real process gets
more processor time failed once under load, and passed every other run.

## B5b — tickets

**Tests: 178 passing** (86 core, 31 kernel logic on the Mac, 23 that boot the
kernel, 14 host, 12 simulator-driven, 12 real processes).

The release kernel's demo: the kernel starts `launcher` with three tickets
(print, start hello, start intruder). It gives `hello` the print ticket, gives
`intruder` nothing, and waits for each.

```
[hello] hello from a program
[hello] it got 8 KB more memory and used it
program hello ended: exited with code 0
program intruder ended: touched kernel memory
[launcher] the intruder I started was stopped, as it should be
program launcher ended: exited with code 0
```

New hostile programs, two rounds each: `no_tickets` (forged and missing
tickets), `parent` (too much memory, missing and wrong-kind tickets, passing
on a child's ticket, waiting twice; its children print only if given the
ticket), `orphan_maker` (ends while its child runs forever), `bomb` (keeps
starting copies of itself) and `recycler` (starts and waits 20 times on a
limit that fits 3 at once). Program and kernel memory still came back
exactly between rounds.

Broken on purpose, 6 defenses, each in its own copy with its own build
folder:

| Defense removed | Caught by |
|---|---|
| Printing needs the print ticket | `no_tickets` printed without one |
| Starting needs a start ticket | `no_tickets` started a program with a made-up ticket |
| A child's ticket cannot be passed on | Kernel logic test, and the hostile test |
| Loans stay within the starter's limit | `bomb` grew without limit; the test ran out of time |
| Programs end with their starter | `spin` never ended, so neither did `orphan_maker`; the test ran out of time |
| Waiting pays the loan back | `recycler` managed only 3 |

One of my own mistakes: the first run of these mutations shared one build
folder between copies. The copies keep their files' old timestamps, so the
build tool reused the previous copy's broken build, and three results were
really the third mutation again. Rerun with a build folder per copy (above).

## B6a — files

**Tests: 202 passing** (86 core, 43 kernel logic on the Mac, 24 that boot the
kernel, 11 disk reader, 14 host, 12 simulator-driven, 12 real processes). The
full suite passed 6 of 7 runs after the last change (the stack fix, below).

The release kernel's demo: the kernel starts the file system with the memory
disk, then `librarian` with a ticket to the whole disk. The librarian opens
DOCS, gets back a ticket for DOCS only, and starts `reader` with just that.

```
[librarian] the disk holds: DOCS, SECRET, HELLO.TXT
[librarian] starting reader with the DOCS folder only
[reader] NOTE.TXT says:
[reader] this note lives in DOCS, the only folder reader was given
[reader] ../SECRET/KEY.TXT: refused, cannot climb out
[reader] SECRET/KEY.TXT: not found from here
program reader ended: exited with code 0
program librarian ended: exited with code 0
```

The disk reader was fed 20,000 randomly damaged disks, and the program loader
50,000 randomly damaged program files, on the Mac. Neither crashed or looped.

New hostile programs, two rounds each, in the hostile-program test:
`fs_attacks` (climbing out, forged and wrong tickets, short and oversized
messages, writing answers into its own code), `bad_server` (answers too big,
answers it was not asked for, abandons a caller, then crashes while callers
wait) and `stranded` (the caller on the other side, which checks it gets the
right refusal each time). A program file with writable code is refused.
Program and kernel memory still came back exactly between rounds.

Broken on purpose, 8 defenses, each in its own copy with its own build folder:

| Defense removed | Caught by |
|---|---|
| `..` refused in paths | Disk reader test, and the release demo read SECRET |
| Kernel writes answers only into writable memory | `fs_attacks` (exit 35) |
| Kernel stamps each message with the ticket's badge | `fs_attacks` (exit 8) |
| An abandoned caller is told | **Missed at first**; caught after `bad_server` learned to abandon a caller (the test ran out of time) |
| Loader refuses parts that are both writable and runnable | Loader tests |
| Loader fix-ups only into data | Loader tests |
| Answer must fit the caller's room | `stranded` (exit 3, then the test ran out of time) |
| Callers told when their server crashes | `stranded` never ended; the test ran out of time |

Two real bugs the tests found, both fixed:
1. **Loader overflow.** A program file claiming a huge memory size made the
   page count overflow. It is now refused before any arithmetic.
2. **The file system read stale bytes.** `fs_attacks` sent a message shorter
   than the request needs, and the server read the missing part from the
   previous message still in its buffer. It now reads only what was sent.

My own test mistakes, fixed: a folder-loop disk ended early, so it never
looped; a hand-built program file had parts I meant to be apart touching, and
headers overlapping its tables.

### A kernel stack overflow found while measuring

Measuring the longest wait for the processor meant running the hostile test
over and over, and it failed 2 times in 27: the kernel stopped with "ran
off a stack". The thread that ran off was the test kernel's own check
thread, which starts the hostile programs. In a debug build its lists of
programs and tickets took about 23 KB of its 32 KB stack, and starting a
program another 7 KB. B6a's new programs, and the ELF loader, tipped it
over whenever a timer interrupt landed at the deepest point. The guard page
under the stack caught it, as designed.

Fix: the lists live on the heap. The check function's frame went from about
14 KB to 3 KB, and about 9 KB of copying helpers went away. The release
kernel never had this problem: its deepest path a program can trigger is
about 7 KB. Stack depth is now a known gap in SECURITY.md.

| Kernel | Hostile test runs that crashed |
|---|---|
| Before the fix | 2 of 27 |
| Fixed | 0 of 40 |

The longest any kernel thread waited for the processor during the hostile
test, over those 40 runs: 30 to 121 ms, median 76 ms (B5a: 40 to 69 ms
over 8 runs; there are more programs now).

After the fix the full suite passed 6 times out of 7. The one failure was a
kernel boot test whose output I did not keep. It did not come back in 15
further runs of the boot tests or in 5 full runs. Seen once, not identified;
my guess is a time limit hit while about 30 kernels were being rebuilt at
once, right after the change.


## B6b — the SD card

**Tests: 216 passing** (86 core, 56 kernel logic on the Mac, 25 that boot the
kernel, 11 disk reader, 14 host, 12 simulator-driven, 12 real processes). The
first full run failed two tests, for a reason in my own test (mistake 2
below); after that the suite passed 4 runs in a row, the last 3 after the
fix.

The release kernel's demo now does the files demo twice: on the memory disk,
then on the SD card through a second copy of the file system that sees only
the card's data section.

```
SD card: reading its data section (2048 blocks from block 4096)
[librarian] the disk holds: DOCS, SECRET, README.TXT
[librarian] starting reader with the DOCS folder only
[reader] NOTE.TXT says:
[reader] this note lives on the SD card, in DOCS
[reader] ../SECRET/KEY.TXT: refused, cannot climb out
[reader] SECRET/KEY.TXT: not found from here
program reader ended: exited with code 0
program librarian ended: exited with code 0
```

The boot section's `CONFIG.TXT` never appears. Without a card the kernel
says `SD card: not used: no card found` and the memory disk demo is
unchanged.

Booby-trapped cards in QEMU, each booted on its own: an old (1 GB) card, a
blank partition table, a damaged entry, no data section, a non-FAT32 data
section, one overlapping the boot section, one past the end of the card, a
data section of random bytes, and one with a real start block over random
folders. Every one gave a plain message or a failed file system, never a
kernel crash, and the memory disk demo ran unchanged each time.

On the Mac: the driver against a fake card that is missing, old, never
powers up, goes silent after each of its first 14 commands or in the middle
of a read, stays busy, answers nonsense, or reports errors, plus 3,000 runs
where every register reads random; and the partition table check with hand
cases and 100,000 randomly damaged tables.

`block_attacks`, two copies at once sharing the card, in the hostile test:
past the end of the section, numbers that would wrap round to the boot
section, bad addresses, a made-up ticket, and 400 reads checked for
consistency while the other copy reads.

Broken on purpose, 5 defenses, each in its own copy with its own build
folder:

| Defense removed | Caught by |
|---|---|
| Card reads kept inside the data section | `block_attacks` (exit 4: read one block past the end) |
| Partition table: data section overlapping another | Partition tests, hand cases and random tables |
| DMA never turned on | Driver tests ("DMA was turned on") |
| Time limits on every wait | Driver tests for a silent card and a stuck controller never finished |
| Old cards refused | Driver test, and the QEMU test with a 1 GB card |

What QEMU confirmed: it treats a card of 2 GB or less as an old card, as
real cards do, so test images are 4 GB sparse files (3 MB on disk).

My own mistakes, found and fixed:
1. The fake card reported a timeout for command 0 with no card in the slot.
   Real controllers, and QEMU, complete it: it expects no answer.
2. The card boot test first booted all its cards at once. Every boot of one
   kernel wrote the same log file, so they read each other's output; each
   boot now has its own. Then, in a full run, the 10 QEMUs at once slowed the
   Mac enough to fail two other boot tests (a flood test that could send
   only 64 KB, a hostile test past its time limit). The cards now boot one
   at a time, which takes about 3 seconds.
3. My mutation script's time limit stopped cargo but not the hung test it
   had started; I stopped that process by hand.

Not tried: a real Pi 3 and a real card.

## B7 — the shell

**Tests: 231 passing** (86 core, 59 kernel logic on the Mac, 26 that boot the
kernel, 11 shell line editing, 11 disk reader, 14 host, 12 simulator-driven,
12 real processes). The suite passed 4 full runs in a row before the last
test was added, and once after.

The release kernel, booted with the demo card, typed into over the serial
port:

```
MiniOS shell. Type help to see the commands.
minios> ls card:
[ls] DOCS/
[ls] SECRET/
[ls] README.TXT          21 bytes
program ls ended: exited with code 0
minios> ls mem:DOCS
[ls] EMPTY.TXT            0 bytes
[ls] LONG.TXT          3000 bytes
[ls] NOTE.TXT            58 bytes
program ls ended: exited with code 0
minios> ps
[ps]   NO  NAME            STATE     MEMORY       CPU
[ps]    3  fs              running   256 KB    623 ms
[ps]    4  fs              running   256 KB    602 ms
[ps]    5  shell           running  1024 KB    597 ms
[ps]   10  ps              running   128 KB      0 ms
program ps ended: exited with code 0
minios> cat card:DOCS
cat: that is a folder, not a file
minios> secret-pass^C
minios>
```

The `ps` above is about 14 seconds after boot: the two file systems and the
shell, all only waiting, used about 4% of the processor each, the cost of
waiting by checking every 10 ms.

In QEMU, through the shell: every command in the release kernel, wrong
lines (no disk, unknown disk, a folder for `cat`, a missing file, an
unknown command), `ls card:` without a card, and the bad SD cards from B6b
(the memory disk still works, and a card whose file system failed is
reported as such). In a test build: Ctrl-C stopping a program that never
gives up the processor (`program spin ended: stopped by its starter`),
keys typed meanwhile not reaching the next line, and `shell_attacks`, a
command that tries to read keys, show untagged text, stop, check and start
programs with every ticket number, read its text and the program list with
bad addresses and too little room, and use the list after giving it up.
In the hostile test: a program that crashes at once is started 4 times by
the keeper, which then gives up.

On the Mac: line editing (backspace, Enter as `\r`, `\n` or both, Ctrl-C,
the 128-character limit, escape sequences), 200,000 random keys, command
parsing, the tickets each kind of command gets, and the output filter for
every byte value.

Broken on purpose, 6 defenses, each in its own copy:

| Defense removed | Caught by |
|---|---|
| Reading keys needs the keyboard ticket | `shell_attacks` (exit 4: it read keys with its print ticket) |
| Stop actually ends the program | Ctrl-C test: `spin` never ended |
| The keeper gives up after 3 restarts a minute | Hostile test never finished |
| A text command gets only its print ticket | Line test of the tickets each kind gets |
| Untagged text loses control codes | Filter test |
| The keyboard ticket cannot be passed on | Ticket test |

A flood of input: in one QEMU run the kernel took 1 MB in 5 seconds and
dropped about 850,000 bytes of it in one go, with the shell barely running
until the flood stopped. Input interrupts arrive as fast as QEMU can send
them. The shell answered as soon as it ended.

My own mistakes, found and fixed:
1. `shell_attacks` first expected the program list request to answer two
   numbers; it answers one, and the second register keeps what the program
   put there.
2. Test builds print `SURVIVED` if the kernel lives through its test, and
   the new shell test build was missing from the list of builds where that
   is expected.
3. I changed the flood test from "flood for 3 seconds" to "send 256 KB",
   because under a full run QEMU took less than the test asked for in 3
   seconds. My first version hung up by dropping the connection instead of
   shutting it down; a copy was still open, QEMU takes one connection at a
   time, and the test's second connection never got through. It looked like
   a kernel stall until I measured it.
4. `cargo kernel` used QEMU's default serial setting, where Ctrl-C quits
   QEMU, so the shell's Ctrl-C would have ended the whole machine. It now
   reaches MiniOS; Ctrl-A then X leaves QEMU. Checked through a pipe, not a
   real terminal.

Not tried: a real Pi 3 and a real keyboard.

## B8 — attack and harden

**Tests: 241 passing** (86 core, 65 kernel logic on the Mac, 28 that boot
the kernel, 11 shell line editing, 11 disk reader, 14 host, 12
simulator-driven, 12 real processes, 2 that check `SECURITY.md`).

The release kernel, booted with the demo card. The two `ps` are three idle
seconds apart: the file systems used nothing in between, and the shell
only what it took to run `ps`. In B7 the same three programs had each used
about 600 ms by 14 seconds after boot, from checking every 10 ms.

```
minios> ps
[ps]   NO  NAME            STATE     MEMORY       CPU
[ps]    3  fs              running   256 KB      1 ms
[ps]    4  fs              running   256 KB      8 ms
[ps]    5  shell           running  1024 KB     12 ms
[ps]    8  ps              running   128 KB      0 ms
program ps ended: exited with code 0
minios> ps
[ps]   NO  NAME            STATE     MEMORY       CPU
[ps]    3  fs              running   256 KB      1 ms
[ps]    4  fs              running   256 KB      8 ms
[ps]    5  shell           running  1024 KB     16 ms
[ps]    9  ps              running   128 KB      5 ms
program ps ended: exited with code 0
```

New attacks, all in QEMU:
- `patient` gives up on `late_server` after 200 ms, then calls again; the
  server's late answer to the first call is thrown away, and the second
  call gets its own answer.
- `chatty` prints 16 KB as fast as it can: it took about 2,050 ms (8 KB at
  once, then 4 KB a second), and a short program started meanwhile
  finished in about 40 ms.
- `peek` aims at `secret`'s memory and stack from its own memory, reading
  and writing: ended three times, and the secret was unchanged.
- `deserter` starts `sleeper`, which sleeps for ever, and ends: the sleeper
  ended with it at once.
- `chains` makes 4,000 random requests in chains (open, pass on, drop, use
  again, calls with too little time, starts, stops, waits), checking every
  answer against a model of its tickets. All matched.
- In the shell test build, `ls card:` on a file system that never answers:
  the shell gave up after 5 s and carried on.
- A test kernel scans all memory in use for a typed marker: found while it
  was on the line, gone everywhere after Ctrl-C.
- The real shell, without its keyboard ticket, ended at once four times;
  the keeper restarted it three times and gave up.
- A 256 KB flood of input: nothing dropped any more in QEMU, since input
  now waits in the port while the buffer is full.
- Deepest kernel stack in the hostile run: about 8 KB of 32 KB.

Reviewed by reading, as an attacker would: every `unsafe` block and every
request handler. One weakness found and fixed (the key reader cleared
without checking who it was).

Broken on purpose, 7 defenses, each in its own copy:

| Defense removed | Caught by |
|---|---|
| An answer goes only to the call it was for | `FAIL a caller stops waiting when its time is up, and a late answer is thrown away` |
| Printing is paced | `FAIL a program that prints too much is slowed down, and others still print` |
| A program's children are woken when it ends | The hostile run stalled; the test failed on its time limit |
| Keys wake the shell | Typing test: no echo |
| Input is held while the buffer is full | Flood test: input was dropped |
| The shell wipes a dropped line | Memory scan: the marker stayed in program memory |
| A call gives up when its time runs out | `FAIL a caller stops waiting ...` (`patient` got the late answer) |

The stack check found what the hand count in B6a had missed: unoptimized
test kernels reached 22 to 28 KB of their 32 KB stacks (a program starting
another goes through the scheduler core's tree code and the heap, and
unoptimized code gives every small function a big frame). The same test,
optimized, measures 7 to 8 KB. Raza chose to optimize the test builds
(D108). The path was found by instrumenting a test kernel (since
removed).

One full run had `the kernel keeps running while programs attack` fail: the
check thread waited 1,531 ms for the processor once (the limit is 1 s;
alone it measures about 40 ms, and in two later full runs about 100 ms).
That run may have overlapped the Mac sleeping, which QEMU's clock counts
and the test's does not; an earlier run showed 59 s for the same reason.
Not proven either way.

My own mistakes, found and fixed:
1. My first `wake_where` kept a list of 256 thread numbers on the stack,
   and unoptimized code copied it several times: it alone was the deepest
   stack in the first measurement. It now wakes one program at a time.
2. My debugging copy of the return addresses, on the stack, ran a stack
   into its guard page. The machine stopped cleanly, as designed.
3. The memory scan printed only when its result changed, starting from
   "clean", so a clean first scan printed nothing and the test waited for
   ever.
4. Two of my first breakages tested the wrong thing: removing the time
   check from a call also left a subtraction that could go below zero, and
   the kernel stopped on its overflow check instead. Redone by ignoring the
   time limit.
5. The test kernel's waits for its own programs had no limit, so a broken
   defense hung the run instead of printing FAIL. They now give up after
   30 s.

Not tried: a real Pi 3, a real keyboard, and a guided fuzzer (undecided,
D102).

## B9a — the kernel starts on a PC

**Tests: 264 passing** (86 core, 71 kernel logic on the Mac, 5 loader logic
on the Mac, 28 that boot the Pi kernel, 12 that boot the PC kernel, 11
shell line editing, 11 disk reader, 14 host, 12 simulator-driven, 12 real
processes, 2 that check `SECURITY.md`).

Before writing anything, a 3 KB UEFI test program checked the plan:
QEMU's PC firmware starts it in about 2 seconds on this Mac. QEMU's
processor (`max`) has NX, SMEP, SMAP, UMIP and RDRAND, but no CET and no
"invariant" cycle counter; the firmware leaves the interrupt controller in
its classic mode at 0xFEE00000. `qemu64` lacks SMEP, SMAP and RDRAND.

The release build, booted in QEMU's PC, with two lines typed:

```
MiniOS loader
hello from MiniOS
board: PC, privilege level: ring 0
memory: 23 MB for the kernel, 480 MB for programs, kernel heap 0 bytes used
no programs on this machine yet (B9b); typed keys come back
hello from the keyboard
this is MiniOS on a PC
```

Ready 1.3 s after QEMU starts. The loader and kernel together are one
342 KB file. On `qemu64`:

```
MiniOS loader
MiniOS cannot run safely on this processor: it cannot stop the kernel from running program code (no SMEP)
```

The kernel started on the first boot. Between 8 and 32 MB the firmware
keeps 1 MB for itself, so the kernel has 23 MB there.

Broken on purpose, each in its own copy:

| Defense removed | Caught by |
|---|---|
| SMEP not switched on | Self-check: `FAIL the kernel cannot run program code` |
| No emergency stack for a fault while handling a fault | Stack overflow test: the machine never reported anything |
| PC data pages runnable | The kernel's own audit at boot: `KERNEL PANIC` (memory rules) |
| Serial input not asked for again when some is left in the port | **Not caught**: the flood test still passed |
| Serial input not held while the buffer is full | **Not caught**: the flood test still passed |

Why the last two pass is my reading, not checked in QEMU's source: its
serial port seems to push back on the sender when full, and to raise the
interrupt again on every change. A real 16550 chip, as I understand it,
raises it once (it is an edge), so both are kept, and recorded in
`SECURITY.md` as untested.

Found along the way:
1. The memory check expected the test's junk next to the first frame it is
   given. On the PC the firmware works in that memory and leaves its own
   leftovers (the neighbour held 0xe8, not 0xaa). The check now takes
   frames until it reaches the junk, checks each one is clean, and accepts
   any leftover in the neighbour, the test's or the firmware's.
2. The thread crash tests were started by the Pi's demo, which the PC does
   not have yet, so the PC ran on without crashing. Moved to the shared
   test code.
3. The SECURITY.md checker did not look in the loader's folder, so it
   reported the loader's tests as missing. It now does.

Not tried: VMware or another VM (D117), a real PC, other processor cores.

## B9b — programs, screen and keyboard on the PC

**Tests: 291 passing** (86 core, 86 kernel logic on the Mac, 6 loader
logic on the Mac, 28 that boot the Pi kernel, 23 that boot the PC kernel,
11 shell line editing, 11 disk reader, 14 host, 12 simulator-driven, 12
real processes, 2 that check `SECURITY.md`).

The release build in QEMU's PC, typed on from its PS/2 keyboard only (the
serial line is ignored in release builds, D122), read back from the
screen by the test, letter by letter, against MiniOS's own font:

```
hello from MiniOS
board: PC, privilege level: ring 0
screen: 160 by 50 letters
memory: 23 MB for the kernel, 480 MB for programs, kernel heap 8000 bytes used
[hello] hello from a program
[hello] it got 8 KB more memory and used it
program hello ended: exited with code 0
program intruder ended: touched kernel memory
[launcher] the intruder I started was stopped, as it should be
program launcher ended: exited with code 0
SD card: not used: this machine has no card reader
MiniOS shell. Type help to see the commands.
minios> echo HiTHERE !!
[echo] HiTHERE !!
program echo ended: exited with code 0
minios> ls mem^C
minios> _
```

The whole B8 attack suite runs on the PC too, with 21 attacks of the
PC's own (ports, control and model registers, descriptor tables, `swapgs`,
the AC and trap flags, far jumps into the kernel, and so on). A program
reading the door is told "touched the door into the kernel", one reading
past it "touched kernel memory". Deepest kernel stack 7832 bytes of
32768; longest wait for the processor 80 ms (59 ms with the screen off).

Broken on purpose, each in its own copy:

| Defense removed | Caught by |
|---|---|
| AC not cleared on the way into the kernel (SMAP switched off by a program) | Attack suite: the kernel stops |
| The trap flag let through on the way back to a program | **Not caught**: the processor clears it on every entry anyway, so the mask is a second guard |
| The door stack not wiped after a program | **Not caught at first.** Added a check that the stack is clean after every attack; now `FAIL nothing of a program is left on the door stack` |
| One page more than the door in programs' tables | The audit at boot: the kernel stops |
| Serial typing taken in a release build | The release screen test |

Found along the way:
1. **The screen kept a copy of every typed line.** Its first version kept
   a grid of letters to scroll and redraw; the shell shows what is typed,
   so the dropped-line scan found the line in the kernel's heap (with the
   screen off it passed). Raza decided the screen keeps no copy (D124):
   it now scrolls by moving its own pixels and draws the cursor by
   turning pixels around.
2. **Scrolling by moving pixels was slow at first.** With every pixel
   checked on its own, a short program next to one printing 16 KB took
   220 ms (39 ms with the screen off), enough to fail the printing check
   when many QEMUs ran at once. Clearing alone cost most of it. Checking
   each run of pixels once instead brought it to 31 ms.
3. **QEMU lets a program flush the caches** (`wbinvd`, and `invd`) at
   ring 3, which real processors refuse. The hostile program that tries
   is expected to end normally in QEMU; recorded in `SECURITY.md` as
   untested.
4. A program's first instruction on a PC need not be 4-aligned; the
   program loader expected it to be (the Pi's rule) and refused the file
   system's program. The rule is now per processor.
5. In the assembler's Intel syntax, `(end - start)` reads as a memory
   address, not a number; text lengths are now worked out when the
   program runs.
6. The test harness: QEMU's control socket takes one connection at a
   time, cuts a file name at its first blank (the project's folder has
   one), and the serial log keeps backspaces as typed, so the test applies
   them before comparing with the screen.
7. Timing under load: once each, the PC threads test (17 QEMUs at once,
   "longest wait 132 ms") and the Pi SD card test (in a full Pi run)
   failed, and passed on every run since. The SD card failure's
   output was not kept, so its cause is not known.

Not tried: VMware or another VM (D117), a real PC, a USB keyboard, a
flood of keys from the keyboard (the bound is there, not attacked).

## Audit of B9b and its fixes (D125)

An audit against `audit.md` found nine things (F1 to F9). Fixed here: the
program page-table audit (F2), the Pi barrier (F3), the security notes
(F1, F4, F5), a heap test (F5), the heap's comment (F6) and kept failure
output (F8). Left for later by Raza: CI, a pinned toolchain, a license and
an up-to-date `ARCHITECTURE.md` (F9).

1. The new audit found a real bug at once. On a PC, every program's top
   table holds the door. The processor marks that entry as used the first
   time it walks through it, so after a program had run, its top table no
   longer matched what the kernel had written, and the audit after a
   request for memory stopped the kernel ("the door into the kernel is not
   where it belongs"). The door's entry is now written already marked.
   The old check only looked at last-level pages, so it never saw this.
2. Mutation check: with the audit's frame comparison switched off, both
   Mac tests (`the_program_audit_catches_every_broken_table_on_a_pi` and
   `_on_a_pc`) fail with "not the program's own: not caught". Restored
   and passing.
3. Heap with every limit reached at once: 254 programs, each with one
   message waiting on a server that never answers, then the next start
   refused with `TooManyPrograms`. Peak kernel heap: 558,624 bytes on the
   PC and 572,960 on the Pi, of 1,048,576. The test fails above three
   quarters.
4. Failing boot tests now keep their whole serial output in
   `target/failed-boots/`. Checked by failing a test on purpose. It paid
   off at once: after the heap test was added, both attack suites failed,
   and the kept logs showed every check passing. The cause was in the
   test itself: it counts every ended program, and the 254 new ones were
   not counted.
5. Not checked: the Pi barrier, since QEMU sees new table entries without
   it. It needs real hardware.
6. Under a full `cargo test --workspace` run, with Pi and PC QEMUs all
   competing for the Mac, the PC attack suite failed once on the printing
   check: the chatty program was paced as it should be (2066 ms), but the
   short program took 1030 ms against a 500 ms limit. Usually it takes
   32 to 40 ms. It passed in two full PC runs and three runs alone after
   that. The check depends on timing and is left as it is; the kept log
   is what showed the cause.
7. The Rust toolchain on this Mac moved to 1.98, whose clippy now flags
   older code (collapsible `if`s in the core, two test helpers). None of
   it comes from these fixes. It goes with the pinned toolchain, later.

## B9c — the PC's disk, IOMMU and Secure Boot

1. The GPT disk booted on the first try once its boot partition was big
   enough: the firmware reads FAT32 only with at least 65,525 clusters, so
   the boot partition is 34 MB (sparse in the image file).
2. The IOMMU worked on the first boot: one unit on, the disk read through
   it, and MiniOS's partition found (2,048 blocks from block 71,680).
   Serial input kept working through the interrupt filter.
3. The real disk, told to put a block in a kernel frame, was refused: the
   IOMMU recorded a fault from 00:1f.2 (the disk controller) at that
   frame, the frame was unchanged, and the disk read normally afterwards.
4. QEMU's teaching device ("edu"), switched back on as a hostile device
   would be: its write into a kernel frame and its read of it were both
   refused and recorded, and the secret in the frame was unchanged.
5. Faked interrupts showed two places where QEMU's IOMMU differs from real
   ones (its own trace says so):
   - An old-format interrupt written by the device went straight through
     with the filter on. Real IOMMUs refuse those once told to, as MiniOS
     tells them. The first fake carried vector 0, which the processor
     drops, so it did no harm; one with a real vector would have reached
     the kernel in QEMU.
   - A plain write naming the keyboard's filter entry was delivered as the
     keyboard's interrupt: QEMU does not know who sent a plain write, so
     it skips the sender check. Sent as the device's own interrupt message,
     which carries its sender, the same fake was refused (reason 0x26,
     wrong sender). The test uses that.
   Both are recorded as gaps that need real hardware.
6. A flood of 32 KB on the serial line was detected (64 interrupts in one
   tick) and polled; typing worked straight after. With 200 KB the test
   took two minutes, as QEMU takes bytes only as fast as they are read.
   Two tests had the same build folder (`flood`) with different settings
   and were rebuilding over each other; the new one has its own.
7. Secure Boot: Homebrew's QEMU has no empty settings file for its Secure
   Boot firmware. Given a blank one, the firmware writes half of it and
   then stops on its own check (`VariableStore->Size ==
   VariableStoreLength`); a store laid out by hand from the firmware's
   source works. With the test key enrolled, the signed loader boots to
   the shell, with the IOMMU and the disk. The loader with the kernel's
   own "hello from MiniOS" changed inside it, the unsigned loader and one
   signed with another key are each refused: "Access Denied -- rejected
   probably by Secure Boot".
8. Under the Secure Boot firmware the kernel has 5 MB of its own memory
   instead of 23 MB: that firmware keeps more of the first 32 MB. The
   shell ran; the attack suite was not run that way.
9. Five more `unsafe` uses, each counted by the test that guards them: a
   read-only view of the firmware's tables, two 32-bit port instructions
   for PCI, and two for writing the IOMMU's tables out of the caches.
10. In the full run of every test at once, two timing checks failed under
    load and passed when run alone: the PC's printing check (as in the
    audit), and on the Pi, `ls card:` in the Ctrl-C test ("that disk's
    file system did not answer in time"). Both are about how busy the Mac
    is, not about B9c's code; the Pi one is new to this list.

## B10a — a pinned toolchain and reproducible builds (D135)

Release builds of the same commit were made in two fresh clones at
different paths (one with a space in it) and their SHA-256 sums compared:
the Pi kernel, its raw image, the PC kernel and the PC loader.

1. Before any change, all four differed. The clone's full path was inside
   them: the programs depend on `minios-fat`, which lies outside `user/`,
   so its file path was written out in full (panic messages carry it).
   Paths inside a workspace were already relative.
2. With the repository's folder stripped from paths, the files still
   differed. Cargo gives each library an internal name, made from its full
   path when it lies outside the workspace. The name appears in the
   programs' symbols and decides the order of their code, so the `fs`
   program came out with its functions in a different order. Removing the
   symbols hid the names but not the order (the PC kernel matched once by
   chance, then not). The fix that works is a link, `user/minios-fat`, so
   the library is inside the workspace. Symbols are then kept.
3. Telling Cargo "do not strip" also turns off its default of dropping
   debug details in release builds: the Pi kernel grew past what the boot
   page tables cover and failed to link. So nothing is passed.
4. The loader still differed by 10 bytes: the linker writes the build time
   and links a separate debug file. Cargo's `strip` setting reaches the
   compiler but does not change this for UEFI programs (`/DEBUG` is passed
   regardless). `/Brepro` alone was not enough. `/DEBUG:NONE` with
   `/Brepro`, from `loader/build.rs` in release builds only, works.
   Development builds still have the debug file, and the kernels' and
   programs' debug sections and symbols.
5. With all of it, the four files are identical in both clones and in the
   working repository. `kernel/check-reproducible.sh` repeats the check; run
   on the commit before these changes it reports every file as different.
6. The release boot tests (Pi 3, Pi 4, PC, Secure Boot) start files with
   the same SHA-256 as the checked ones, and pass.
7. The full run: 307 passed, 2 failed, both timing checks under load that
   passed when run alone: the Pi attack suite ran out of time during the
   printing flood, and on the PC one thread waited 91 ms in the fairness
   check.

## B10a — the README's recording and CI (D135, D136)

1. `kernel/record-boot.py` boots the release PC and saves QEMU's screen
   ten times a second while typing four commands: about 150 pictures over
   20 seconds. The first GIF came out at 640 by 480: before the firmware
   sets up the screen, QEMU shows a smaller placeholder ("Guest has not
   initialized the display"), and ffmpeg shrinks every picture to the
   first one's size. Only pictures at the kernel's size (1280 by 800) are
   now kept, cropped to the top 38 rows. With 16 colors the GIF is 28 KB.
2. The CI workflow was checked locally as far as possible: the YAML
   parses; every clippy run it makes is clean; the summary script, given
   the last full test log, gives the same totals (307 passed, 2 failed)
   and names the two failures; the reproducibility script works from a
   shallow clone, as GitHub's checkout is. It has not run on GitHub yet.
3. zsh does not split `--features $f` into two words where bash does; the
   workflow writes `--features=$f`, which works in both.
4. The first run on GitHub (macOS 26, Apple silicon): formatting, clippy
   and both builds passed. The reproducible-build job passed, and its four
   SHA-256 sums are the same as the development Mac's: two machines agree.
   Three tests failed, none of them a broken defense:
   - Secure Boot: Homebrew gave the runner QEMU 11.1.4, not 11.2.0. Its
     firmware refused all three bad loaders, but says "Access Denied"
     instead of "rejected probably by Secure Boot". The test now accepts
     either; it still checks that MiniOS never starts.
   - PC thread fairness: one thread waited 157 ms with two tests running
     at once. CI now runs one test at a time.
   - The Mac's suspend test: its 80 ms worker finished before four 5 ms
     steps had passed, so it could not be paused. It now works for 400 ms.
5. The second run: the three fixed tests passed (308 passed, 1 failed).
   The Pi's thread checks failed even alone: a wait of 131 ms (limit
   120) and a sleep that ran long. QEMU ties the Pi's clock to the host's,
   so a small shared runner pausing QEMU shows up as late threads.

## B10a — thread timing on the instruction clock (D137)

1. With `-icount shift=0,sleep=off` (1 ns per instruction) the Pi's thread
   checks pass with a longest wait of 60 ms, shares of [309, 300, 300] ms
   and the honest and cheating threads at 460 and 468 ms: the same numbers
   on three runs, and again with eight processor-hogging loops running on
   the Mac, where the run took 15 s instead of 8. Under load before, the
   same check had measured 91 ms (Mac) and 131 ms (CI).
2. The PC took 25 s at 1 ns per instruction, mostly its firmware; at 2 ns
   (`shift=1`) 15 s, the Pi 4 s, with the same results (PC shares vary by
   a few ms, waits 59 to 60 ms). `shift=1` is used for both.
3. The check that 3 s of the kernel's clock take 2.5 to 3.5 s of real time
   cannot work on the instruction clock; it is now its own test on each
   machine, on QEMU's normal clock.
