# MiniOS design decisions

One entry per decision. **Raza** = decided by Raza. **Delegated** = Raza
asked the agent to choose. **Default** = a small item the agent filled in
from the approved plan's proposal; change any of these freely.

A decision that changes gets a new entry saying what it supersedes; an
entry is corrected in place only to record how it was built (as D132). Search for `D66.` to find entry D66.

## Index by subsystem

| Subsystem | Decisions | Document |
|---|---|---|
| Scheduler core (Part 1) | D1 to D24, D41, D42 | [docs/subsystems/scheduler-core.md](docs/subsystems/scheduler-core.md) |
| Project scope, security goals, rules | D25 to D40, D43, D44, D47, D59, D104, D134 | [docs/architecture.md](docs/architecture.md), [SECURITY.md](SECURITY.md) |
| Workspace and build | D29, D45, D108 | [docs/reference/build.md](docs/reference/build.md) |
| Boot | D46, D48 to D50, D110, D111, D115, D116, D118 | [docs/subsystems/boot.md](docs/subsystems/boot.md) |
| Interrupts and time | D51 to D55, D132 | [docs/subsystems/interrupts-and-time.md](docs/subsystems/interrupts-and-time.md) |
| Memory | D56 to D60, D68 to D70, D121 | [docs/subsystems/memory.md](docs/subsystems/memory.md) |
| Threads | D61 to D65 | [docs/subsystems/threads.md](docs/subsystems/threads.md) |
| Programs and requests | D67, D71, D72, D76, D77, D85, D96, D98, D101, D106, D107, D120, D129 | [docs/subsystems/programs.md](docs/subsystems/programs.md), [docs/reference/requests.md](docs/reference/requests.md) |
| Tickets | D66, D73 to D75, D78, D79 | [docs/subsystems/tickets.md](docs/subsystems/tickets.md) |
| Messages and files | D33, D80 to D83, D86 to D88 | [docs/subsystems/ipc-and-files.md](docs/subsystems/ipc-and-files.md) |
| Storage | D84, D89 to D93, D113, D126 | [docs/subsystems/storage.md](docs/subsystems/storage.md) |
| IOMMU and DMA | D38, D114, D127, D130, D131, D133 | [docs/subsystems/iommu.md](docs/subsystems/iommu.md) |
| Console and input | D112, D119, D122 to D124 | [docs/subsystems/console-and-input.md](docs/subsystems/console-and-input.md) |
| Shell | D94, D95, D97, D99, D100 | [docs/subsystems/shell.md](docs/subsystems/shell.md) |
| Testing and hardening | D49, D102, D103, D105, D109, D125 | [docs/reference/testing.md](docs/reference/testing.md) |
| Secure Boot tooling | D128 | [docs/reference/build.md](docs/reference/build.md) |
| Open, or to do later | D117 (the VM), D102 (fuzzer), to-dos in [PLAN.md](PLAN.md) | — |

## D1. The clock lives outside the core (Raza)
Time is owned by the outer driver (`sim.rs`). Core types (`manager`,
`scheduler`, `process`, `stats`, `ready_queue`) only receive `now_ms` as an
argument and never read a clock, spawn threads or do I/O.
**Why:** MiniOS should later be portable to kernel mode, where the timer
interrupt plays the driver's role. **Rejected:** a clock inside `Manager`
or inside processes.

## D2. Scheduling policy is a trait (Raza)
`Scheduler` trait in `scheduler.rs`: `enqueue`, `dequeue`, `pick_next`,
`on_tick`, `queued`. `Manager` holds a `Box<dyn Scheduler>`.
**Rejected:** an enum of policies, a struct with a mode flag.

## D3. The scheduler owns the ready queue (Delegated)
`Manager` keeps the table and the `running` slot. Each scheduler owns its
own ready collection, because FIFO and Round Robin use the linked
`ReadyQueue` while CFS will use a heap. `check_invariants` reads the queue
through `Scheduler::queued()`.

## D4. Accounting is a separate `Stats` struct (Raza)
`stats.rs`. `ProcessRecord` keeps only what the scheduler reads
(`nice`, `weight`, `vruntime`, `backend`, `state`). `Manager` holds the
stats in a `BTreeMap<ProcId, Stats>` (Default: separate map rather than
stored in the table; invariant I5 keeps both in sync).

## D5. Generic queue, linked list now, heap for CFS (Raza)
`ReadyQueue` stays a hand-written linked list with a caller-chosen key.
A heap is wanted for CFS (min `vruntime`) and comes in that milestone.
Decided in D12: a hand-written indexed heap.

## D6. Simplified nice-to-weight table (Raza)
`NICE_MIN..=NICE_MAX` is -5..=5, using Linux's own weights for that slice
(nice 0 = 1024). `vruntime` advances by `ran * 1024 / weight`, in the
units described in D15.
Nice is validated when a process is inserted: out of range returns
`TableError::InvalidNice` (Default: standard range check, no silent
clamping; it surfaces as `ManagerError::Table(InvalidNice)`).

## D7. Metrics are a struct (Raza)
`Metrics` holds per-process cpu, wait, turnaround and response time, plus
integer averages (no floats in the core, for kernel portability). Wait is
turnaround minus CPU time (no I/O in the model). Only exited processes are
included.

## D8. Invariants (Raza: "standard ones")
I1-I4 unchanged. Added I5 (stats and table hold the same ids) and I6
(CPU charged + CPU remaining = burst). "`vruntime` never decreases" is
enforced by construction (it only ever has values added) and checked by a
simulation test rather than in `check_invariants`, which has no history.

## D9. Tick size and slice (Default)
The driver owns the tick; `Sim::new(manager, tick_ms)` with 1 ms in use.
The Round Robin slice will be a configuration value on that scheduler.
**Still open** if you want a different default.

## D10. Backend stays `Simulated` only (Default)
Real child processes come in their own milestone.

## D11. Classic CFS first, improvements later (Raza)
Implement classic CFS (vruntime, weighted slices, min_vruntime). Later
improvements, such as Linux's EEVDF (lag and virtual deadlines), would be
added as separate policies behind the same trait and compared.

## D12. Hand-written indexed heap for the CFS queue (Raza)
`indexed_heap.rs`: a binary min-heap on `(key, seq)` plus an id-to-position
map, so remove-by-id is O(log n) and there are no stale entries. `seq`
makes ties break in arrival order (this is what makes CFS with equal nice
behave like Round Robin).
**Rejected:** `BinaryHeap` with lazy deletion (stale entries),
`BTreeSet` (not a heap), the linked list (O(n) insert).

## D13. min_vruntime clamp on enqueue (Raza)
Whenever a process becomes Ready (new, resumed, or preempted) the CFS
scheduler sets `vruntime = max(vruntime, min_vruntime)`. A process that was
stopped for a long time therefore cannot come back with a tiny vruntime
and monopolize the CPU. No sleeper bonus yet (a later improvement).
Consequence: `Scheduler::enqueue` takes `&mut ProcessRecord` so the
scheduler can adjust the vruntime.

## D14. Round Robin and CFS parameters (Default)
Round Robin: the slice is a constructor argument (`demo compare` uses
10 ms). CFS: `CfsConfig { target_latency_ms: 20, min_granularity_ms: 2 }`.
The period is `max(target_latency, n * min_granularity)`; a task's slice is
`max(min_granularity, period * weight / total_weight)`. It is preempted when
it has run its slice, or, after the minimum granularity, when its vruntime
is more than a slice ahead of the leftmost queued task.

## D15. vruntime is in virtual microseconds (Default, needed)
A 1 ms tick at nice -5 adds 1024/3121 = 0.33 virtual ms, which integer
division rounds to 0, so a heavy process's vruntime would never advance.
`vruntime` therefore counts virtual microseconds
(`ran_ms * 1000 * 1024 / weight`).

## D16. Real processes go through an `Executor` trait (Raza)
`executor.rs` defines `Executor` (`spawn`, `resume`, `stop`, `kill`,
`poll_exit`, `running`). `Manager` holds an optional `Box<dyn Executor>`
and calls it when processes change state, so the core never touches
`std::process` (D1). A kernel version would implement the same trait.
`Backend::External { handle }` carries only an opaque handle.
**Rejected:** the manager returning a list of actions for the driver to
perform (the manager's state and reality could drift apart).
Mapping: spawn leaves the process stopped (= Ready); dispatch = resume
(SIGCONT); preempt or suspend of a running process = stop (SIGSTOP); exit,
kill and remove = kill (SIGKILL, idempotent). The OS-level process is
running exactly when the manager's state is Running (invariant I7).

## D17. We spawn our own `worker` binary (Raza)
`src/bin/worker.rs` stops itself at startup (SIGSTOP), then burns CPU for
the requested number of CPU-ms and exits with code 0. Its burst is
measured in process CPU time, so time spent stopped does not count.
**Rejected for now:** arbitrary commands (I/O-blocking processes).

## D18. `nix` for signals, no `unsafe` (Raza)
`nix` with features `signal`, `process`, `time`. No `unsafe` in MiniOS.

## D19. Real processes are charged wall-clock time while Running (Raza)
The driver supplies wall-clock `now_ms`/`dt_ms`; a real process is charged
`dt_ms` for every tick it spends Running. Fine-grained accounting from OS
CPU time can come later.

## D20. Exits are detected by polling `waitpid` each tick (Raza)
`Executor::poll_exit` is `waitpid(WNOHANG)`. No `SIGCHLD` handler for now.

## D21. Clean-up rules for real processes (Default, follows from D16-D20)
- Workers run in their own process group (a terminal Ctrl-C does not hit
  them directly; MiniOS cleans them up).
- `kill` is idempotent and reaps, so no zombies.
- `OsExecutor` kills and reaps every remaining child when dropped
  (including on panic unwinding); `Manager::shutdown` does it with
  bookkeeping first.
- If the executor reports that a process has vanished while the manager
  expects it to be there (resume/stop fails), the process is marked Exited
  with no code and no signal ("lost") rather than leaving a ghost.
- Ctrl-C in the real-time demo is handled with the `ctrlc` crate (safe API;
  `nix` only offers `unsafe` signal handlers). The handler only sets a
  flag; the driver then shuts down.
- A hard kill (`kill -9`) of MiniOS cannot clean up: stopped workers would
  stay stopped. Leak check: `pgrep -fl 'target/(debug|release)/worker'`
  (a bare `grep worker` also matches macOS's own `mdworker`), clean with
  `pkill -9 -f 'target/(debug|release)/worker'`.

## D22. Findings that changed the design (found by testing real processes)
- An exit noticed while waiting for a stop is held by the executor
  (`pending_exit`) and delivered on the next poll. `resume` on such a
  process is a no-op that reports "running", so the manager's next tick
  collects the real exit status instead of losing the process (D21).
- The real-time driver charges a running process from the end of the
  previous tick (`charged_to_ms`), not from the start of the step, so no
  wall time between ticks is dropped.
- Tests that involve real processes wait for events (a worker becoming a
  zombie, a stop being reported), never for fixed sleeps.

## D23. Failure handling rules (Default, from the bug review)
- A process the manager has taken off the scheduler's queue must end up
  Running or Exited, never Ready-but-unqueued; failures are recorded as
  "lost" (I8: every Ready process is queued).
- No blocking wait on a worker without a timeout (`OsExecutor` stop
  timeout, default 5 s); a worker that misses it is killed and reported as
  an error.

## D24. Running workers are nudged with SIGCONT every tick (Default, from bug #12)
macOS can lose a SIGCONT sent just after a process reports a stop, leaving
a worker asleep with 0 CPU while the manager believes it runs. SIGCONT is
idempotent, so `OsExecutor::poll_exit` re-sends it every tick to a process
that should be running (a lost one costs at most one tick). Code that waits
on a worker without polling can call `OsExecutor::nudge`. Caveat for later:
if arbitrary programs are ever scheduled (D17), a spurious SIGCONT can
interrupt a blocking system call with EINTR in a program that installed
signal handlers.

---

# Part 2: MiniOS on bare metal (Raspberry Pi)

## D25. Target board: Raspberry Pi 3B or 4 (Raza)
Whichever is easier to get. Both are 64-bit ARM (aarch64) and well
documented for bare-metal work. Because it is not settled which one, the
board-specific code (addresses, interrupt controller) must be easy to swap.
**Rejected:** Pi 5 (peripherals behind the RP1 chip, few bare-metal guides,
no QEMU emulation).

## D26. QEMU first, real hardware after (Raza)
Development runs in QEMU on the Mac. Milestones are demoed on the real Pi
once it is available. **Rejected:** hardware only (an SD-card swap per
build, debugging blind without a serial cable).

## D27. Scope: kernel plus a real OS, expandable (Raza)
Target is Level 1 (boot, console, exceptions, timer interrupt, kernel
threads on the existing schedulers) and Level 2 (user mode, per-process
address spaces, syscalls, loaded programs, a shell). Level 3 items
(filesystem on SD, multicore, signals, framebuffer, ...) are added as they
come. **Rejected:** stopping at a kernel-only Level 1.

## D28. Keep the userspace MiniOS (Raza)
The simulated and real-process drivers stay as the host test harness for
the shared scheduler core. Parts of them may be ported to bare metal
later. **Rejected:** retiring it.

## D29. Cargo workspace with a `no_std` core (Raza)
Three crates: `minios-core` (`no_std` + `alloc`: the scheduler core),
`minios-host` (today's `sim`, `realtime`, `os_executor`, worker, CLI) and
`kernel` (bare-metal aarch64). The compiler now enforces the rule that the
core never touches `std`. **Rejected:** one crate with feature flags.

## D30. Rust, written from scratch (Raza)
Public Rust-on-Pi tutorials are used only as a reference for hardware
details (boot, UART, registers). **Rejected:** forking a teaching kernel
(Rust tutorial kernels, or xv6 in C).

## D31. MiniOS is a security-focused OS (Raza)
Security is the core purpose of the OS and is designed in from the start.
All code is written with known attacks in mind, and those attacks and their
defenses are written down in `SECURITY.md`. **Why:** Raza wants an OS that
does better against the attacks going around today. **Rejected:** building
a general teaching OS and adding security afterwards.
The specific design is in D32-D38.

## D32. Permissions are capabilities (Raza, was S1)
A program can use only what it was explicitly handed. **Why:** "you get
what you are given only". **Rejected:** users and permissions as in Linux,
where a program can do anything its user can.

## D33. Small kernel, risky parts outside it (Raza, was S2)
Between a monolithic kernel and a microkernel: risky parts, such as the
file system, run as unprivileged programs. **Rejected:** monolithic (any
driver bug exposes everything), full microkernel (much more work).
**Limit:** a driver that controls DMA can reach all memory unless the
machine has an IOMMU. The Pi 3/4 have none we can rely on, so there the
kernel must keep control of DMA itself (see D38).

## D34. Programs are started with `spawn` (Raza, was S3)
The parent lists exactly what the child receives. **Rejected:**
`fork`/`exec`, where the child inherits everything.

## D35. Signed programs first, signed boot later (Raza, was S4)
**Rejected:** no signing; doing both at once.

## D36. Malicious programs and files come first (Raza, was S5)
Attackers holding the machine are handled later. **Rejected:** covering
physical attackers from the start.

## D37. The Pi is the development board, a normal machine is the goal (Raza)
MiniOS should end up running on an ordinary computer. CPU-specific and
board-specific code therefore stays separate from the rest of the kernel.
The machine is decided in D39.

## D38. Make the GPU and DMA path as hard to reach as possible (Raza)
On the Pi the GPU can reach all memory, so every route to it is closed to
programs. Measures are under "The GPU and DMA path" in `SECURITY.md`.

## D39. The normal machine is an x86-64 PC (Raza, was S6)
The most common kind, and QEMU can emulate one, IOMMU included.
**Rejected:** an ARM computer (reuses more Pi code, but ARM machines vary
more).

## D40. Milestones B0-B9 confirmed, target 2027-01-09 (Raza)
The list in `PLAN.md` is approved. There is no hard deadline; the aim is to
finish within three weeks of 2026-12-19.

# B0: workspace split

## D41. The core returns errors instead of crashing (Raza)
A crash in a kernel takes down the whole machine. Every `expect`, `unwrap`
and `assert!` in the core's non-test code is now an error
(`ConfigError`, `QueueError::Corrupt`, `TableError`), and a failed `add`
undoes itself. Time sums saturate instead of overflowing. The test
self-checks (`check_invariants`) stay. **Rejected:** keeping the crashes.

## D42. The number of processes is capped (Raza)
`Manager::with_max_processes`, checked before a real process is spawned.
Exited processes count until removed, because they still use memory.
**Why:** without a cap one program can use up all memory. **Rejected:**
waiting until B5. The default of 256 is the agent's pick (Default).

## D43. No third-party code in the core or kernel (Raza)
Exceptions need Raza's approval. The likely one is a well-reviewed
cryptography library for signed programs. The Mac-side crate keeps `nix`
and `ctrlc`. **Rejected:** allowing popular libraries.

## D44. No floating point in the kernel (Raza)
The kernel is built for `aarch64-unknown-none-softfloat`. **Why:** the
floating-point registers hold programs' data; a kernel that uses them must
save and restore them perfectly or it leaks or corrupts that data.
Programs may still use floating point. **Rejected:** allowing it.

## D45. Where things went in the split (Default)
- The simulator and the Topic 1 ownership exercises live in `minios-host`.
- Scheduler tests driven by the simulator moved with it, to
  `minios-host/tests/scheduling.rs`, with the same checks.
- `FakeExecutor` is compiled for tests only, so it never reaches the kernel.
- Release builds keep integer overflow checks on.

# B1: first boot

## D46. Pi 3B first, then check the Pi 4 (Raza)
Likely the board Raza will get; QEMU support is older and better tested.
**Rejected:** Pi 4 first. The board is chosen when building (feature `pi4`,
otherwise Pi 3), and the kernel stops if the processor does not match, since
the two boards have hardware at different addresses (Default).

## D47. `unsafe` only in the hardware modules (Raza)
Only `kernel/src/arch` (processor) and `kernel/src/board` (board) may use
it. The compiler refuses it in every other module. **Rejected:** `unsafe`
anywhere with a comment.

## D48. A kernel crash stops the machine (Raza)
It prints the error over serial, then stays stopped. **Rejected:** reboot,
which gives an attacker unlimited retries.

## D49. Kernel tests report through a QEMU exit, test builds only (Raza)
Semihosting is a debugging back door, so a release build with a test feature
does not compile, and a test checks that the release kernel contains no such
instruction. **Rejected:** relying only on printed text.

## D50. Boot details (Default)
- The kernel continues only on core 0, at EL2, on the processor it was built
  for. Anything else stops silently, because on the wrong board the serial
  port is not where the kernel expects it.
- Until B2 every processor exception stops the machine without a message.
- Floating point is also switched off in the processor, so D44 does not rest
  on the compiler alone.
- The kernel tests are in `minios-host/tests/kernel_boot.rs`, so `cargo test`
  needs QEMU and the `llvm-tools` component.

# B2: interrupts

## D51. The timer ticks every 10 ms, adjustable (Raza)
`TICK_MS` in `kernel/src/arch/timer.rs`. The CFS settings assume finer ticks
and get tuned in B4. **Rejected:** 1 ms (more overhead).

## D52. Full crash reports in development, basics in release (Raza)
A release kernel says only what kind of crash it was: no registers, memory
addresses, messages or source locations, since those help an attacker.
**Rejected:** everything, always.

## D53. Typed input goes into a fixed-size buffer (Raza)
When it is full, new input is dropped and counted. **Rejected:** a growing
buffer, which lets input use up memory. The size of 256 bytes is a Default.

## D54. Interrupts on the Pi 3 only for now (Raza)
The Pi 4 has a different interrupt controller. It still boots, without
interrupts, and gets them only if Raza ends up with one.

## D55. Interrupt details (Default)
- Only the timer and the serial port are switched on. An interrupt from
  anything else is treated as a bug and stops the kernel.
- Crash reports run on their own emergency stack, since a broken stack may
  be the cause.
- Only printable characters are echoed, because control codes can make the
  terminal on the other end misbehave.
- Work done per interrupt and per pass of the main loop is bounded, so
  constant input cannot take over the kernel (found by testing).

# B3: memory

## D56. The kernel lives at high addresses (Raza)
Programs will get the low addresses. The address itself is not the
protection: every page is marked kernel-only and the processor checks each
access. **Rejected:** staying at low addresses, which means moving in B5.

## D57. Out of memory refuses the request (Raza)
The machine stops only if the kernel itself cannot continue. **Rejected:**
always stopping, which lets a program crash the system.

## D58. Memory is wiped when freed (Raza)
And once before its first use, so nothing from before boot is seen.
**Rejected:** wiping only when handed out (secrets linger), or both.

## D59. No `unsafe` unless it is impossible without it (Raza)
Tightens D47: being in a hardware module is not a reason by itself. The
memory manager's decisions are safe Rust working with numbers. Only turning
a number into memory, and the processor instructions, are `unsafe`, in
`arch`. A test fails if the amount of `unsafe` grows. **Rejected:** a new
module that may use it; an outside library.

## D60. Memory details (Default)
- The kernel uses the first 512 MB of memory, and the kernel heap is 1 MB.
  The GPU takes its share from the top of the first 1 GB; using more memory
  means asking its firmware how much is left.
- All free memory is mapped for the kernel, writable and never runnable.
  Once programs exist, the kernel can therefore still reach their memory
  directly. To be reconsidered in B5.
- The heap keeps its records away from the memory it hands out, so writing
  past an allocation cannot corrupt them. Freeing something that is not an
  allocation stops the kernel.
- Only the four device pages in use are mapped.
- The kernel checks its own page rules at every boot.
- Process names are at most 64 bytes, so a full process table has a known
  maximum size. It fits in the kernel heap.

# B4: threads

## D61. The kernel schedules with CFS (Raza)
The fairest of the three. **Rejected:** Round Robin, FIFO.

## D62. CFS tuned to 10 ms ticks (Raza)
A turn is at least 10 ms, aiming to get round everyone within 60 ms.
**Rejected:** ticking faster.

## D63. A crashing kernel thread stops the machine (Raza)
It may have damaged data the rest of the kernel relies on. From B5 a
crashing program only ends itself. **Rejected:** ending just the thread.

## D64. Shared data is protected by pausing interrupts (Raza)
Enough for one core. **Rejected for now:** multi-core locks, which come if
MiniOS ever uses more cores.

## D65. Thread details (Default)
- The scheduler core makes every decision. The kernel is one more `Executor`
  (D16), so the same code runs on the Mac and on the Pi. `Manager` can now be
  built from named types, which lets the compiler check that it is safe to
  share between threads.
- Up to 256 threads, each with a 32 KB stack and a 32 KB unmapped gap below
  it. Asking for more threads, or running out of memory for a stack, is
  refused.
- A thread that leaves early is charged at least 1 ms. Otherwise it could run
  for free by always leaving just before a tick.
- An ended thread's stack is wiped once the processor is off it.
- Printing waits its turn instead of pausing interrupts, because the serial
  port is slow and typed input would be lost. Crash reports do not wait.

# B5: programs

## D66. Programs hold numbered tickets kept by the kernel (Raza)
A program's permissions are a list the kernel keeps for it. The program only
holds numbers into its own list, so a stolen or guessed number is useless to
another program. Built in B5b. **Rejected:** secret codes held by the program,
which can leak or be guessed.

## D67. A bad request returns an error; touching foreign memory ends the program (Raza)
Honest programs have bugs too, so a malformed request only gets an error.
A program that itself reads, writes or runs memory that is not its own is
ended. A bad address handed to the kernel inside a request is a bad request,
so it gets an error. **Rejected:** ending the program for any bad request.

## D68. The kernel sees a program's memory only while handling it (Raza)
The kernel opens one page of one program at a time, for one copy, then closes
it again. The rest of the time no program memory is in its view. A kernel bug
can then reach at most the memory of the program being served. This is our
software stand-in for PAN, which the Pi's processors lack. To be revisited
after B9 with real speed measurements. **Rejected:** keeping all memory in
view (one kernel bug exposes every program, and ret2dir-style attacks).
Supersedes the second point of D60.

## D69. Each program has a memory limit, taken from its starter's share (Raza)
Everything a program costs counts against it, including its page tables. In
B5a the kernel starts every program and sets the limit; from B5b a program
gives part of its own share to the programs it starts. **Rejected:** no
limit, which lets one program use up all memory.

## D70. Programs load at random addresses from B5 on (Raza)
Its code, stack and extra memory each land at an unpredictable place.
**Rejected:** adding it later, which is harder.

## D71. B5 comes in two parts (Raza)
B5a runs programs safely and attacks them with hostile programs. B5b adds the
tickets (D66) and lets programs start other programs.

## D72. Program details for B5a (Default)
- A program runs at EL0 inside its own kernel thread, which serves its
  requests. Requests (number in x8, answer in x0, negative = refused): exit,
  write text, give way, sleep, and more memory. An unknown number or a bad
  argument is refused (D67).
- Memory is split in two. The kernel's 28 MB is always in its view. The
  other 480 MB is for programs and is only reachable through a one-page
  window, opened for one copy and closed again with interrupts paused
  (D68). While the kernel runs, the program half of the address space shows
  an empty, read-only table.
- Each program has its own page tables and one of 255 address-space numbers.
  Its code, its 16 KB stack (with an unmapped page below) and its extra
  memory each sit in their own gigabyte, at a random page: about 27 bits of
  randomness each, from the board's random number generator. If that gives
  nothing, the program is refused rather than placed predictably.
- Code is read-only, data is never runnable, and the kernel may run none of
  it. Every program's tables are checked against these rules when it starts.
- Everything a program costs counts against its limit: code, stack, extra
  memory and page tables (D69). Programs get memory a page at a time, at
  most 256 pages per request and 512 MB in all.
- Programs start with every register at zero, cannot pause interrupts, read
  the clock or the performance counters, use floating point, or touch caches
  and system registers. Doing so ends them.
- Program text is shown with every line tagged `[name]`, and anything but
  printable characters replaced, so it cannot pass for the kernel. Until the
  tickets of B5b, every program may write.
- Until there is a loader (B7), programs are small assembly programs built
  into the kernel, kept as data and copied into program memory.
- A program's end is reported as `program NAME ended: WHY`. Debug builds add
  where it happened (D52).

## D73. The first tickets: printing, and starting one built-in program (Raza)
"Print" and "start program X" are the only tickets for now. Memory stays a
limit (D69). Later milestones add their own, such as files in B6.
**Rejected:** more kinds now, such as reading the clock.

## D74. Tickets are handed over only when a program is started (Raza)
The starter lists exactly which of its own tickets the new program gets
(D34). Nothing is passed on by default, and no program can hold a ticket
its starter did not have. **Rejected:** passing tickets later, which needs
programs to talk to each other first.

## D75. A ticket is passed on whole (Raza)
**Rejected for now:** weaker copies, such as limited printing.

## D76. When a starter ends, everything it started ends too (Raza)
No program is left running with nobody responsible for it, and borrowed
memory returns along one chain. **Rejected:** programs that outlive their
starter.

## D77. A starter can wait for its own programs and learn how they ended (Raza)
Only for programs it started itself. **Rejected:** starting without any way
to learn the outcome.

## D78. Programs to start are named by their ticket's number (Raza)
"Start program X" tickets name the programs built into the kernel. There are
no names to look up, so nothing to trick. B7 brings real program files.
**Rejected:** names.

## D79. Ticket details for B5b (Default)
- A program holds up to 16 tickets, numbered 0 to 15 in the order it got
  them. The kernel hands the first program its tickets; after that, a
  program's tickets come only from its starter.
- Two new requests. **Start** (ticket, memory limit, which tickets to pass
  on as a bit mask) answers with a new ticket for the started program.
  **Wait** (that ticket) answers how it ended: 0 and its exit code, 1 if it
  failed, 2 if it was stopped. Waiting uses the ticket up. Write now names
  the print ticket it uses.
- The started program's memory limit is lent out of the starter's own
  limit, and comes back when the starter waits for it. Until then it counts
  as used, so a chain of programs can never hold more than the first one was
  given.
- Refused, and the program goes on (D67): a ticket it does not hold, a
  ticket of the wrong kind, passing on a ticket it does not hold or the
  ticket of a program it started, a limit larger than it has left, or no
  free slot for the new ticket. New refusals: no such ticket (-6) and no
  room (-7).
- When a program ends, the kernel stops everything it started (they end
  with `its starter ended` at their next turn or within 10 ms of a sleep)
  and waits for them before freeing its memory. A program that ends without
  being waited for is cleaned up with its starter.

## D80. Programs talk by calling and waiting for the reply (Raza)
The asker sends a small message through the kernel and is paused until the
answer comes back, as in QNX, seL4 and MINIX 3. The kernel copies each
message; nothing is shared between the two programs. If the answering
program ends, everyone waiting on it gets an error instead of hanging.
**Rejected:** mailboxes (full queues, lost replies, more code), shared
memory (either side can change data the other is reading).

## D81. File access is by folder tickets, and the kernel names the asker (Raza)
A program can open only files under a folder it holds a ticket for, as in
Capsicum, Fuchsia and WASI. There is no path that starts from the top. `..`
can never climb above the folder held. Each message to the file system
carries which ticket it came through, stamped by the kernel, so a program
cannot pass for another. **Rejected:** a ticket for the whole disk (every
reader reads everything); a ticket per file (too tedious; may come later as
the shell's way to hand out one file, like a phone's file picker); Unix-style
users and permissions, where a program gets all its user can reach.

## D82. Files are read-only in B6 (Raza)
No writing, so no corruption on power loss, no filling the disk, no two
writers, no deleted data left behind. When writing comes, the plan is a
read-only, checked system area and a separate writable data area, as macOS
and Android do. **Rejected for now:** writing to the memory disk; writing
everywhere.

## D83. FAT32 for both the memory disk and the SD card (Raza)
One disk reader to harden and attack, tested on the memory disk first, and
test disks can be made with ordinary tools. **Rejected:** a simpler format
of our own for the memory disk, which would mean two readers to secure.

## D84. The SD card is read by a small kernel driver, without DMA (Raza)
The file-system program gets a "read block N" ticket and nothing more. The
Pi has no memory guard (IOMMU) we can rely on, and the SD controller's DMA
settings share a register page with everything else, so a program driving
it could reach all memory (D38). **Later (B9):** on the PC, files move to
its own disk, and with the IOMMU the driver can leave the kernel.
**Rejected:** an SD driver as its own program on the Pi; no SD card in B6.

## D85. Programs can be written in Rust, loaded by an early strict loader (Raza)
B7's ELF loader starts now, for programs built into the kernel only, so
Rust programs keep random placement (D70). **Rejected:** a fixed address
until B7 (no random placement for the program that reads untrusted disks);
the FAT32 reader in the kernel (against D33).

## D86. B6 split, disk reader library, no automatic restart (Default, agreed by Raza)
- B6a: programs talking, the file-system program, folder tickets, and a
  memory disk. B6b: the SD card.
- The FAT32 reader is its own small library with no `unsafe`, tested and
  attacked with random disks on the Mac, using our own fuzzer (D43).
- If the file-system program crashes, programs asking it get an error. The
  kernel does not restart it.

## D87. Narrower folder tickets come back in the file system's answer (Raza)
A program asks the file system to open a folder under one it holds; the
answer carries a new ticket for just that folder. Only the program serving
a talking point can make tickets for it, at most one per answer, and the
kernel adds it to the asker's list. This extends D74: besides being handed
over at start, a ticket can arrive in an answer. As in Capsicum and Fuchsia.
**Rejected:** folder tickets made only by the kernel from a fixed list at
boot (the B7 shell could not hand out a folder it picks); the kernel
narrowing tickets on request (more kernel code, two programs per request).

## D88. File details for B6a (Default)
- Opening a file also gives a ticket, and reads name that ticket, a place
  and a length. The number the file system puts in each ticket says which
  folder or file it is, and the kernel stamps it on every message, so the
  file system keeps no list of who opened what: nothing to fill up, nothing
  to mix up between programs.
- Paths are names separated by `/`. `.` and `..` are refused outright, so
  nothing can climb out of a folder. Only short names (8.3) for now: no long
  file names, which keeps the disk reader smaller.
- FAT32 is recognised by its header, and small disks are accepted (as Linux
  does), so the memory disk can be 1 MB. It is built at compile time and
  kept in the kernel image.
- A message is at most 1024 bytes each way. Only the kernel creates talking
  points: one, for the file system. A new request lets a program give up a
  ticket to free its slot.
- Rust programs make requests through one small module of their runtime,
  which needs `unsafe` for the instruction that calls the kernel. The file
  system program itself forbids `unsafe`. Program-side `unsafe` cannot
  weaken the kernel: the kernel already treats every program as hostile.


## D89. Each disk gets its own copy of the file-system program (Raza)
The memory disk stays as the built-in, trusted disk, and the SD card gets a
second copy of the file-system program. A booby-trapped card can crash only
the copy reading it. The disk ticket names which disk it reads.
**Rejected:** one file-system program for both disks (one bad card takes
both down); the SD card replacing the memory disk (no files without a card).

## D90. The disk ticket covers one data section of the card (Raza)
The kernel reads the card's partition table (four fixed entries, range
checks only) and the SD disk ticket covers one data section, never the
section with the boot files. Block numbers are counted from the start of
that section and checked against its end. Same idea as folder tickets: hand
over only what is needed. **Rejected:** the whole card, with the file system
reading the table (it could read the kernel and boot settings); the boot
section (kernel and files side by side once writing comes).

## D91. The driver waits by checking, stepping aside, and giving up (Raza)
Between checks of the card the reading thread lets other threads run, and
every step has a time limit, after which the read fails with an error. A
slow or broken card cannot freeze the machine. **Rejected:** spinning (a bad
card freezes everything); interrupts (more code where kernel bugs live; can
come later if speed matters).

## D92. The Pi 3's standard SD controller (EMMC) (Raza)
It follows the published SD host standard, which PC card readers also use,
so the work carries to B9. Its DMA settings are on the same register page;
the driver never turns DMA on, and stays in the kernel (D84).
**Rejected:** Broadcom's own SDHOST controller (little documentation,
nothing carries over).

## D93. SD details for B6b (Default, agreed by Raza)
- Modern cards only (SDHC and SDXC, block-addressed). Older cards are
  refused: one code path.
- Every answer from the card is treated as untrusted, like disk contents.
- No block cache in the kernel. If reads are slow, the cache goes in the
  file-system program.
- Tests boot QEMU's Pi 3 with good, damaged and missing card images.
- Details picked while building: the data section is the second entry of
  the partition table; the first is taken to be the boot section. Card
  images for tests are 4 GB sparse files, because QEMU, like real cards,
  treats anything up to 2 GB as an old card. A failed card read is a new
  refusal, "disk failed". The card is set up once, at start; one at a time
  through the driver. 1-bit bus at 25 MHz at most, no retries.

## D94. Only the shell can read the keyboard (Raza)
Typed keys go only to the holder of a keyboard ticket, which the kernel
gives to the shell alone. The shell does its own echo and backspace. No
other program can read what is typed, so no keyloggers.
**Rejected:** a separate console program serving lines to others (one more
program and more messages, nothing gained yet); the kernel collecting whole
lines (line editing in the kernel, against D33).

## D95. A command gets exactly what was typed (Raza)
The shell opens what the command line names and hands the command a ticket
for that alone: `cat DOCS/NOTE.TXT` gets that one file, `ls DOCS` that one
folder. Like a phone's file picker; Capsicum works this way. A command
cannot go looking for files that were not named.
**Rejected:** fixed rules per command (more than needed, rules hidden in
the shell); programs declaring what they want and the user confirming (people
click yes without reading; needs a declaration format).

## D96. Commands stay built into the kernel for B7 (Raza)
Nobody can swap a program by editing the card. Loading from the card comes
later as its own step, only with a check that the program is approved;
which check (a signature library as a D43 exception, our own signature
code, or a kernel-held list of SHA-256 fingerprints) is still open.
**Rejected for now:** unsigned programs from the card (whoever edits the
card picks what runs, a habit we would have to undo).

## D97. `ps` needs a ticket and never sees addresses (Raza)
The kernel gives the shell a "list programs" ticket, which the shell passes
to `ps`. It shows name, state, memory and processor time, never addresses,
so random placement stays useful.
**Rejected:** only the shell's own children (hides the file systems); any
program listing all programs (tells attackers what is running).

## D98. Ctrl-C is a hard stop, by the child ticket (Raza)
Only the program that started a command can stop it, through the child
ticket it already holds; the shell does this on Ctrl-C. The command ends at
once, the kernel frees everything it held, and its own children end with it
(D76). The "who may stop it" part stays a ticket either way.
**Rejected:** no stopping (one runaway command freezes the shell); Unix-style
signals with handlers (any program of the same user may send them, and
handlers that interrupt mid-step are a known source of holes, such as
OpenSSH's CVE-2024-6387). **Later:** when SD writes arrive, "ask first, then
force": a stop request read as an ordinary message, then a hard stop after
about a second.

## D99. A crashed shell is restarted, within a limit (Raza)
The kernel starts a fresh shell with fresh tickets, at most 3 times a
minute, then gives up and says so on the screen. The machine stays usable;
the limit stops a crash loop.
**Rejected:** no restart (as for the file system, D86, but without a shell
the machine is useless); stopping the machine (one shell bug takes all down).

## D100. Shell details for B7 (Default, agreed by Raza)
- Commands: `ls`, `cat`, `ps`, `help`, and `echo` for testing arguments.
- A command gets its tickets plus a text line of at most 256 bytes.
- Typed lines are at most 128 characters; backspace works, other control
  keys are ignored.
- The shell replaces the boot echo and the thread demo; the files demo stays
  in the tests only.
- The shell gets both disk tickets at boot; paths are written
  `card:DOCS/NOTE.TXT` and `mem:HELLO.TXT`.
- Boot tests type commands over QEMU's serial port; a hostile program tries
  to read the keyboard without the ticket.
- Details picked while building: the kernel tells the shell its commands
  and what each is given as its text (`ls:folder cat:file ps:programs
  echo:text`), in the order of its start tickets; test builds add `spin`
  and `shell_attacks`. Each command may use 128 KB, lent from the shell's
  1 MB. Programs' own output stays tagged with their name (`[cat] ...`);
  the shell's prompt, echo and messages go out untagged through its
  keyboard ticket, with anything but printable text, new line and
  backspace turned into `?`. Keys typed while a command runs are dropped,
  except Ctrl-C. `ls card:` hands over the whole disk, as typed. A start
  of the shell that fails counts as an ending. Seven new requests (start
  with text, read own text, read keys, show, stop, check, list programs).
  The files demo moved into the hostile-program tests, and the clock check
  into the thread tests. In `cargo kernel`, Ctrl-C goes to MiniOS and
  Ctrl-A then X leaves QEMU.

## D101. B8 fixes the missing tests and the ways to hog the machine (Raza)
Fixed in B8: (A) the gaps that only lack a test (one program aiming at
another's memory, typed keys really wiped, the real shell crashing into its
restart limit, how deep each kernel stack gets); (B) the ways a program can
slow everything down (checking every 10 ms instead of being woken, a server
that never answers, printing without limit, a flood of input starving the
rest).
**Rejected for now:** login, signed programs, taking tickets back,
restarting the file system, encrypted storage. Each is a feature of its
own and fits better once programs load from a disk (B9). Signing waits
until a program can come from outside the kernel (D96).

## D102. How B8 attacks (Raza)
Hand-written hostile programs for each defense; random requests with
memory inside QEMU (chains of open, pass on, drop, use again, instead of
one-off requests); and a review of every `unsafe` block and request handler
read as an attacker would.
**Undecided:** a guided fuzzer on the Mac (`cargo-fuzz`) for the disk
reader, the program loader, the request decoder and the line editor. It
brings third-party tools into the Mac side; Raza is thinking about it.

## D103. What must be fixed and what may be recorded (Raza)
Always fixed: anything that lets a program read or change what it was not
given, crash the kernel, or pass for the kernel. Fixed when it takes a few
days or less: slowdowns and hogging. Recorded openly: anything that needs
real hardware, and the features left out by D101.
**Rejected:** fixing everything (no end to it); recording everything (a
hole that lets a program out would stay open).

## D104. Every tested defense names its test, and a test checks it (Raza)
Each row of `SECURITY.md` marked tested names the test that attacks it. A
check fails if a named test does not exist, so a defense cannot stay
"tested" after its test is gone.
**Rejected:** keeping it a habit (it has already drifted once: rows were
updated by hand after tests moved).

## D105. No real hardware in B8 (Raza)
No Pi is available yet. The gaps that need one (old translations forgotten
between programs, SD card timing, the real serial speed) stay recorded.
Raza is setting up a VM on a Windows machine; it can run MiniOS under a
second emulator, which helps with B9, but it is not a stand-in for a Pi.

## D106. A caller chooses how long it waits for an answer (Raza)
Every message names how long the caller will wait for its answer, or
"forever". When the time runs out the caller is told no answer came, and
a late answer is thrown away. The shell waits a few seconds for the file
system, then says so and carries on. Fuchsia's calls carry a deadline the
same way.
**Rejected:** one fixed limit set by the kernel (cuts off a slow but
honest server, and the number is a guess); no limit, only stopping the
stuck program (nothing can stop the shell for the person typing).

## D107. A program that prints too much is slowed down (Raza)
Each program has a printing allowance that refills over time. Past it,
the program waits until the allowance has refilled; nothing is dropped,
and other programs' lines get through in between.
**Rejected:** dropping the extra (cuts real output such as a long file);
a cap on all printing over a program's life (a long-running program goes
silent, and a flooder still prints its whole cap at full speed).

## D108. Test kernels are built with the optimizer on (Raza)
B8's stack check found that in unoptimized test builds the deepest kernel
stack reached 22 to 28 KB of its 32 KB (a program starting another goes
through the scheduler core's tree code and the heap, and unoptimized code
gives every small function a large frame). With the optimizer on, the same
test measures 7 to 8 KB. Test kernels and the scheduler core are now built
at optimization level 1 in development builds; debug checks, overflow
checks among them, stay on. The stack check then measures code close to
what runs, and fails if any kernel stack passes half its room.
**Rejected:** 64 KB stacks for every thread (up to 16 MB of the kernel's
28 MB, for memory the release kernel does not need); recording a gap and
loosening the check (it would guard almost nothing, and a test kernel
could still run off its stack).

## D109. B8 details picked while building (agent, for Raza to check)
- Waiting: a waiting program sleeps with no time limit and is woken by
  what it waits for (a message, an answer, its server ending, a program it
  started ending, being stopped, typed keys). Keys wake the shell from the
  interrupt handler, which switches threads at most once per interrupt.
- A call's time limit is a fifth request argument (x4), in ms, `u64::MAX`
  for ever. A call that runs out is refused with a new refusal, 11, "timed
  out". Programs' file-system calls wait 5 s.
- Every call carries a number given by the kernel, and an answer reaches
  only the call it was for.
- Printing: 8 KB at once, then 4 KB a second, per program, for both
  printing and the shell's untagged text.
- Input: when the 256-byte buffer is full, input interrupts are switched off
  until the reader makes room; the input waits in the port.
- The random request chains: 4,000 steps, the seed drawn from the hardware
  random number generator and printed.
- Test builds only: a scan of all memory in use for a typed marker (one
  more `unsafe` block, reading kernel memory by address); a file system
  that never answers in place of a missing card in shell test builds; a
  build in which the real shell lacks its keyboard ticket.
- Every defense table in `SECURITY.md` has a Tests column. A row with no
  test is allowed only where its status is not "Tested".
- Not changed: while a command runs, the shell still checks for Ctrl-C
  every 20 ms.

# B9: the x86-64 PC

## D110. One kernel for the Pi and the PC (Raza)
Both stay. Every test runs on both machines, so machine-specific code
cannot leak into the shared code (D37). B9 is split in three, each with its
own demo: B9a boots the PC (printing, interrupts, memory, threads), B9b
runs programs, the shell and the attack suite there, and B9c adds the disk,
the IOMMU and Secure Boot.
**Rejected:** moving to the PC and freezing the Pi version (the board is
still coming, and nothing would catch Pi-only assumptions).

## D111. The PC starts MiniOS through our own UEFI loader (Raza)
A small loader in Rust, built as a UEFI program, loads the kernel and hands
it a map of memory. No outside code. In QEMU it runs on edk2, the UEFI
firmware QEMU ships with.
**Rejected:** the old Multiboot start (simpler, but old-style and no Secure
Boot); an existing bootloader (outside code, D43).

## D112. A keyboard and the screen on the PC, in B9 (Raza)
Besides the serial line, which the tests keep using: a PS/2 keyboard (every
VM, and many laptops' own keyboards) and text drawn on the screen the
firmware sets up. Goal: MiniOS usable from a VM's own window. Where the
font comes from is still open.
**Rejected for B9:** USB and I2C keyboards (each thousands of lines, and
USB needs the IOMMU first).

## D113. The PC disk is SATA (AHCI) (Raza)
Works on real PCs, QEMU, VMware and VirtualBox. Files move from the SD card
to this disk on the PC.
**Rejected:** virtio (VMs only), NVMe (most code), no disk.

## D114. The IOMMU is required for devices that copy memory (Raza)
Without an IOMMU the disk stays off and the kernel says why. With one, each
device reaches only the memory it was given (the PC version of D38).
**Rejected:** using it only when present and warning otherwise (a hostile
or buggy device could then read everything).

## D115. NX, SMEP and SMAP required, CET when present (Raza)
The kernel refuses to start on a CPU without no-run data pages (NX), without
blocking the kernel from running program code (SMEP), or without blocking
it from touching program memory by accident (SMAP). Return-address
protection (CET shadow stacks) is used when the CPU has it. Whether QEMU's
CPU has it is to be checked before any test is promised.

## D116. Secure Boot with our own key, last step of B9 (Raza)
In B9c: the loader is signed with our own key, the key is enrolled in
QEMU's firmware, and a tampered loader must be refused.
**Rejected:** leaving it for after B9.

## D117. The VM to try on Windows is open (Raza)
Raza will try a VM on his Windows machine (VMware is the one he knows; not
decided). QEMU stays the machine the tests run on; the VM is a check by hand
at demos, from a disk image and a checklist.

## D118. B9a details picked while building (agent, for Raza to check)
- Layout: the Pi's processor and board code moved to `arch/aarch64` and
  `board/pi`; the PC's is in `arch/x86_64` and `board/pc`. Memory, locks
  and the page-table rules are shared; only how a table entry is written
  differs, and both formats are tested on the Mac.
- The loader carries the kernel inside it, so one signature will cover
  both (D116). It checks the kernel file as strictly as a program, puts it
  at physical 1 MB (it must end below 8 MB) and refuses anything that
  would need fixing up after loading. It hands the kernel a list of free
  memory, which the kernel checks.
- The kernel uses the first 512 MB of a PC at most, as on the Pi.
- Required besides NX, SMEP and SMAP: hardware random numbers (RDRAND),
  since program layouts depend on them, and the interrupt controller in its
  classic mode at its usual address. Also switched on: the kernel obeys
  read-only pages, programs cannot read the cycle counter, and UMIP when
  present. CET is not used: QEMU's processor lacks it, so it cannot be
  tested.
- Time: the cycle counter for the clock and the interrupt controller's
  timer for the 10 ms tick, both measured against the old timer chip at
  start.
- Until programs run on the PC (B9b), it echoes typed keys.
- `cargo pc` builds both and boots QEMU's PC. Tests boot QEMU's PC with its
  UEFI firmware and leave it through its exit device.
- Rust's two PC targets (`x86_64-unknown-none`, `x86_64-unknown-uefi`) were
  added with `rustup`: Rust's own standard parts, no outside code.


## D119. The screen's letters are our own (Raza)
The kernel draws text from a letter table written for MiniOS: 95 printable
letters, 8×16 dots each. Nothing from outside, not even data. Raza wants
more fonts later (a to-do in `PLAN.md`).
**Rejected:** a free public-domain font (outside material); the old VGA
text mode, where the graphics card draws the letters (modern UEFI-only PCs
no longer have it).

## D120. Programs reach the kernel through a software interrupt (Raza)
A program's request is a software interrupt the processor sends to the
kernel, switching to the kernel's own stack by itself; the kernel returns
the same way.
**Rejected for now:** the fast `syscall` instruction Linux and Windows use
(the kernel must switch stacks by hand, and the way back has a known Intel
quirk that let programs take over kernels in 2012). It can be revisited
after B9 with speed figures, like D68.

## D121. Programs' page tables hold only a door into the kernel (Raza)
Against Meltdown, where some processors let a program read memory its page
tables forbid: while a program runs, its tables hold only the small entry
and exit code and what it needs, never the rest of the kernel. Each request
or interrupt switches to the full tables and back. A test checks a
program's tables for anything of the kernel's beyond the door. Spectre-type
leaks are recorded as gaps: QEMU cannot reproduce them, so no test can
attack them.
**Rejected:** refusing processors that do not say they are immune (could
refuse Raza's VM; unclear what QEMU reports); ignoring it.

## D122. One shell, typed from the keyboard; serial input in test builds only (Raza)
Output goes to both the screen and the serial line. Release builds read
keys only from the keyboard; test builds read the serial line too, so the
tests keep typing over it. Only the shell reads either (D96).
**Rejected:** reading the serial line in every build (a second keyboard for
whoever reaches the cable or the VM's serial port).

## D123. B9b details (agent's picks, confirmed by Raza)
- US keyboard layout only.
- Screen memory is mapped for the kernel only; programs never draw on it
  directly, only through the kernel's console (the PC version of D38).
- Files come from the memory disk until the PC's own disk (B9c); the SD
  card tests stay on the Pi.
- Every Pi boot test, the B8 attack suite included, also runs on the PC
  (D110).

## D124. The screen keeps no copy of what it shows (decided by Raza)
- **What:** the PC's screen keeps no letters in kernel memory. It scrolls
  by moving the pixels already on the screen, and remembers only where its
  cursor is. The only copy of what is shown is the screen itself.
- **Why:** the shell shows what is typed, so a letter grid in the kernel
  kept every typed line, even one dropped with Ctrl-C. That broke the B7
  defense that a dropped line leaves no copy in memory (D101), found by its
  test once the screen was on.
- **Rejected:** keeping the grid and loosening the test to accept the
  screen's copy (simpler and faster, but a second copy of everything typed
  for as long as it is on screen).
- **Cost:** scrolling reads screen memory, which is slow on real PCs.
  Not measured.

## D125. Fixes from the audit of B9b (Raza)
An audit of `338e456` (report kept out of git) found no way out for a
program, but a page-table check weaker than its comment and a claim in
`SECURITY.md` stronger than the code. Raza approved every fix except the
delivery ones:
- `SECURITY.md` says exactly what is checked, and notes that folder
  tickets assume a well-formed disk and what kernel memory each program
  costs.
- The check of a program's page tables walks them level by level and
  matches every page to the program's own record of it: the frame, the
  address and the rules. Every table is reached once. It runs after a
  program grows too, and is tested on the Mac with broken tables.
- On the Pi, a barrier before a program runs, so the processor sees its
  newest page-table entries.
- A boot test fills every limit at once and checks the kernel's heap
  holds.
- Boot tests keep the whole output of a run that fails.
- The indexed heap's comment gives its real cost.
**Later (Raza):** CI, a pinned toolchain, a license, an up-to-date
`ARCHITECTURE.md`.

## D126. The PC disk holds a boot partition and a MiniOS partition (Raza)
One disk, as on a real install: a GPT partition table, the firmware's boot
partition with the signed loader, and a MiniOS partition with the files.
The kernel's disk driver only ever reads blocks inside the MiniOS
partition, so nothing in the system can reach the loader's blocks. The
same image is what a VM or a real PC would boot. The GPT reader is
untrusted-input code like the other parsers.
**Rejected:** two disks, boot as before plus a second one shaped like the
SD card (less code, but no real PC is laid out that way).

## D127. Intel's IOMMU first; the disk is polled, device interrupts blocked (Raza)
VT-d is supported first (Raza's machine is Intel); on any other PC the
disk stays off and the kernel says why (D114). AMD's IOMMU comes later.
The kernel polls the disk, as it does the SD card, and switches on the
IOMMU's interrupt filter with no device allowed through, so no device can
fake an interrupt by writing to the interrupt address.
**Rejected:** both IOMMUs now (twice the work); letting the disk interrupt
(faster, but the filter must then be set up per device).

## D128. Secure Boot signing with the usual tools, a test key per machine (Raza)
The loader (which carries the kernel and every program, D118) is signed
with the standard open-source tools on the Mac (`sbsign` and a tool that
puts our key into QEMU's firmware). They run only at build time; nothing
of them ends up in MiniOS. Each machine makes its own test key on the
first build; the secret key is never committed. Keys for real PCs are a
later decision.
**Rejected:** writing our own signer (RSA and certificate code, easy to get
subtly wrong in a way that makes Secure Boot look like it works).

## D129. Programs stay built in; the PC disk is read-only (Raza)
Programs stay inside the kernel, so Secure Boot's signature covers them.
Loading programs from the disk needs program signing and is its own
milestone after B9. Like the SD card, the disk is only read.

## D130. B9c details (agent's assumptions, confirmed by Raza)
- The loader passes the kernel the address of the firmware's hardware
  tables (ACPI), needed to find the IOMMU. The kernel checks those tables
  like any untrusted input.
- Devices are found through the classic I/O ports.
- USB keyboards stay out (D112).
- Every new parser gets Mac tests and an attack test. Every feature is
  tested both for correct behaviour and for how it handles wrong
  behaviour: bad input, a hostile device, missing hardware (Raza).

## D131. How DMA is kept in check (Raza)
- Every device starts blocked: only the disk controller gets an IOMMU
  entry. The IOMMU's own tables are in memory no device is given.
- The disk reaches only a fixed, small set of pages: its command
  structures and a buffer. They only ever hold disk data. The kernel
  copies data out before checking it, so a disk changing it afterwards
  changes nothing.
- The "may copy memory" switch (bus mastering) is turned off for every
  device but the disk; a second, weaker layer, since a hostile device can
  ignore it.
- A device outside every IOMMU unit's watch has its switch turned off, the
  disk is not turned on, and the kernel says which device and why.
- Tests prove the wall both ways: the disk reads correctly through the
  IOMMU; a DMA test device aimed at kernel memory is blocked, noticed, and
  the memory is unchanged; a faked interrupt is blocked; the disk is
  refused with no IOMMU and when it is outside the IOMMU's watch.
**Rejected:** giving the disk its pages only during each transfer (taking
access back correctly is a classic source of bugs, for little gain since
the pages hold nothing secret); warning and carrying on for devices
outside the IOMMU's watch.
**Later (Raza, a to-do):** the window before the kernel switches the
IOMMU on, while the firmware and loader run. For now the IOMMU is turned
on as the kernel's first device step, and the kernel prints whether the
firmware promised to keep its own DMA protection on during startup.

## D132. Two lines through the interrupt filter, handled the hybrid way (Raza)
On a PC the keyboard and serial port interrupt through the I/O APIC, and
with the IOMMU's interrupt filter on (D127) those would be blocked too. So
the filter lets exactly two interrupts through: the keyboard's and the
serial port's, and only from the I/O APIC, whose identity the filter
checks. No device that copies memory may raise any interrupt.
Those two lines are handled the hybrid way (interrupt mitigation, as in
network drivers' "NAPI"): input interrupts as usual, which answers at
once; a line that interrupts more than 64 times in one 10 ms tick is
switched off and polled on each tick until a tick finds it quiet, then
switched back on and checked once more. Interrupts are good at answering
at once; polling holds up against a flood.
*Built as:* the budget form above, not "off after the first byte": the
serial port holds only 16 bytes, so polling every 10 ms from the first
byte would lose fast input on a real PC, which is why polling alone was
rejected. Real input stays far below the budget (about 8 interrupts per
tick at the serial port's full speed); only a stuck or hostile device, or
an emulator, reaches it.
**Rejected:** polling them only (up to 10 ms late, and fast serial input
overflows the port's 16-byte buffer between checks); leaving old-style
interrupts unfiltered (any device could fake one).

## D133. B9c details (agent's picks while building, for Raza to check)
- Signing uses `osslsigncode`, the usual Authenticode signer on a Mac:
  `sbsign` is not packaged for it. The key goes in with `virt-fw-vars`
  (from `virt-firmware`), installed in its own Python environment under
  `target/` by `kernel/secure-boot-tools.sh`, without its `crypt_r`
  dependency, which does not build here and only its password helpers use.
- QEMU's Homebrew build has no empty settings file for its Secure Boot
  firmware, so the tests write one, laid out as the firmware's source
  lays it out. The test key and a stranger's key are made on first use in
  `target/secure-boot/`.
- The disk sees its mailbox at address 0x1000 and its buffer at 0x2000,
  not where they really are. Three or four levels of IOMMU tables, as the
  IOMMU supports.
- Every IOMMU unit is switched on, each blocking every device it watches.
  A unit the firmware left with its queue or filter on is refused, which
  keeps the disk off. Faults are recorded, never signalled by interrupt.
- Devices are found on PCI segment 0. Bridges keep their "may copy"
  switch on, since they only pass on what devices behind them send.
- Memory the firmware reserves for devices (RMRR) is not honoured: only
  the disk gets any memory (a gap in `SECURITY.md`).
- The disk is the first SATA disk on the first AHCI controller. Disk 1 is
  still called `card:` in the shell on both machines; renaming it is part
  of the delivery to-dos.
- The hostile device in the tests is QEMU's teaching device ("edu"),
  allowed to name any address. A device posing as the keyboard is tried
  with its own interrupt message, since QEMU only checks the sender of
  those.
- `cargo pc` boots the same GPT disk, with an Intel IOMMU.

## D134. How the documentation is organized (Raza)
The documentation is rebuilt around what a reader needs, after studying
Hubris, Firecracker, Fuchsia and Linux:
- `README.md` is a hub: what MiniOS is, its status, a quick start and a
  map. It is the one place that says how the repository was made: the
  code was written with an AI coding agent; the architectural decisions
  are Raza's (this file says whose each one is), and Raza reviewed the
  work.
- `docs/` holds a getting-started guide, an architecture overview, one
  document per subsystem (all with the same sections), references (the
  requests programs make, the build, the tests, a glossary) and
  `history/` for the course material MiniOS grew out of.
- `SECURITY.md`, `DECISIONS.md`, `PLAN.md` and `EXPERIMENTS.md` stay at
  the top. `SECURITY.md` keeps its milestone order, so the order MiniOS
  was built in stays visible, and gains a trust model, a table of what
  each milestone (B0 to B9c) meant, and how to report a vulnerability
  (GitHub's private reporting).
- MiniOS's own names stay (tickets, the door, requests); the standard
  term is given where each first appears, and in the glossary.
- Each fact has one home: `SECURITY.md` says what is defended and
  tested, this file says why, the subsystem documents say how, and link
  to the others rather than repeat them.
- Source comments are changed only where they are wrong.
*Rejected:* a `CONTRIBUTING.md` (Raza: not wanted; the rules live in the
architecture document); regrouping `SECURITY.md` by subsystem (it would
hide the order MiniOS was built in); a documentation website, one file
per decision, an RFC process (too much for a project this size);
deleting the course material (moved to `docs/history/` instead).
*Later:* a license (Raza).

## D135. CI, a pinned toolchain, and byte-for-byte reproducible builds (Raza)
- **Toolchain:** Rust 1.98.1, pinned in `rust-toolchain.toml` with the
  three targets and the components the build needs. Updating it is a
  deliberate one-line change.
- **CI:** GitHub Actions on macOS, matching the development machine. It
  runs formatting, clippy with warnings as errors, both machines' builds,
  and `cargo test --workspace`, every QEMU boot test and the Secure Boot
  test included. On every push to any branch, and on pull requests.
- **Flaky timing tests:** the boot tests run with less parallelism; no
  automatic retries, which could hide a real failure.
- **Test results:** a summary table on each run's page, the serial output
  of any failed boot attached to the run, and a status badge in the
  README. Made from `cargo test`'s own output, no extra tools.
- **Supply chain:** only GitHub's own actions, each pinned to a commit.
  Rust comes from the runner's rustup, reading the toolchain file. Builds
  use `--locked`.
- **Reproducible builds,** in Raza's definition: given the same source and
  the specified build environment, independent builds produce
  byte-for-byte identical binaries. CI builds the kernel and the loader
  twice, in different places, and fails if they differ. If something
  varies that cannot be removed simply, the agent stops and asks.
- The old clippy lints are fixed first, so that clippy can be an error.
- **How the builds were made reproducible** (found while building; Raza
  agreed to each step): the repository's folder is stripped from file
  paths in the programs (`--remap-path-prefix`, added by `kernel/build.rs`);
  the programs reach `minios-fat` through a link inside `user/`
  (`user/minios-fat`), because Cargo names a library by its full folder
  path when it lies outside the workspace, and that name decides the
  order of the code; a release loader is linked with no separate debug
  file and a date stamp made from its contents (`loader/build.rs`).
  Development builds keep all their debug information. The check is
  `kernel/check-reproducible.sh`.
*Rejected:* Linux runners (Linux validation is deferred); Mac tests only
(would skip most security tests); automatic retries; `cargo-nextest` and
community actions (outside code); reproducible inputs only (not what
reproducible means).

## D136. The README's opening: badge, boot recording, diagram, highlights (Raza)
Straight after the introduction, the README gets four things; the rest
stays as it is.
- **CI badge:** CI is built first (D135), then the badge is added, so it
  shows a real result from the start.
- **Boot recording:** a GIF of the PC's own screen, booting into the shell
  and running a few commands. Made by a script: QEMU saves pictures of its
  screen and receives the typing, `ffmpeg` (already installed) turns the
  pictures into a GIF. Repeatable, no screen-recording permission, no new
  tools. Kept in `docs/media/`.
- **Architecture diagram:** Mermaid, drawn by GitHub from text in the
  README: programs, tickets, the kernel, the hardware with the IOMMU in
  front of the disk.
- **Highlights:** four, each backed by tests or SECURITY.md: every defense
  attacked by a named test; programs get only their tickets and the file
  system runs outside the kernel; `unsafe` counted and capped; the PC's
  IOMMU, Secure Boot and reproducible builds.
*Rejected:* a badge before CI exists (shows no status); a terminal
animation of the Pi (looks like a terminal, not a computer starting);
asciinema and agg (two new tools); a hand-drawn SVG diagram (goes out of
date silently).

## D137. Thread timing tests run on QEMU's instruction clock (Raza)
The two thread-timing tests (Pi and PC) boot QEMU with `-icount`: the
machine's time moves with the instructions it runs, not with the host's
clock. Their limits (longest wait, fair shares, sleep length) then measure
MiniOS's scheduler alone, the same on every machine, instead of how often
a busy host pauses QEMU. The limits stay as they are. Any check against
the host's real clock is reconsidered, as the instruction clock does not
follow it; if this gets complicated, the agent stops and asks.
*Rejected:* skipping the timing tests in CI (CI would not check
fairness); a larger paid runner; looser limits (weaker tests); retries
(D135).
