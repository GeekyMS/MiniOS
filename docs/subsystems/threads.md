# Threads

## Purpose

Kernel threads are the unit of scheduling. Every program runs on a kernel
thread of its own, which also serves its requests, so programs and the
kernel's own work share one run queue. The scheduler core decides who
runs; this subsystem carries the decision out by switching stacks.

## Source

| File | Contents |
|---|---|
| [`kernel/src/threads.rs`](../../kernel/src/threads.rs) | Spawning, ending, sleeping, waking, the tick, the switch decision |
| [`kernel/src/slots.rs`](../../kernel/src/slots.rs) | Which thread slots are in use, with generation numbers |
| [`kernel/src/arch/lock.rs`](../../kernel/src/arch/lock.rs) | `Lock<T>` and `without_interrupts` |
| [`kernel/src/arch/memory.rs`](../../kernel/src/arch/memory.rs) | `Stack`: thread stacks and their guard gaps |
| `kernel/src/arch/*/context.s` | The register save and stack switch, per processor |

## Design

```mermaid
flowchart LR
    TICK["timer interrupt<br/>every 10 ms"] --> ON["threads::on_tick<br/>charge running thread,<br/>wake sleepers"]
    ON --> MGR["minios-core Manager<br/>(CFS: 60 ms latency,<br/>10 ms granularity)"]
    MGR -- "preempt?" --> SW["switch_if_needed:<br/>save stack pointer in PAUSED[slot],<br/>load the next one"]
    REQ["give_way / sleep / pause /<br/>exit / wake"] --> MGR
```

- **The kernel is an executor.** `threads.rs` implements the core's
  `Executor` trait (`KernelThreads`). The core's `Manager` holds every
  thread as a process record with an external handle (a slot and its
  generation), and makes every decision; the kernel never picks a thread
  itself (D61, D65).
- **Two locks, never nested the wrong way.** `PROCESSOR` holds the slots,
  stacks and who is on the processor; `SCHEDULE` holds the manager and the
  sleep table. `PROCESSOR` is never held while taking `SCHEDULE`.
- **Locks pause interrupts.** With one core, `Lock<T>` is mutual exclusion
  by pausing interrupts; its `busy` flag can only be found set if code
  takes a lock it already holds, which panics (D64).
- **Switching.** Each thread's saved stack pointer is in `PAUSED[slot]`.
  A switch saves the current registers on the current stack, stores its
  stack pointer, and loads the next. A new thread's stack starts with a
  frame that enters `threads::begin`.
- **Sleeping and waiting.** `sleep_ms` and `pause` suspend the thread in
  the manager with a wake-up time; `pause(FOREVER)` waits until `wake`.
  A wake-up that arrives before the thread pauses is remembered
  (`woken`), so it is not lost. Interrupt handlers wake threads with
  `wake_from_interrupt`, which never switches.
- **Idle.** When nothing is ready, the boot code's own stack runs the
  idle loop, which waits for interrupts.
- **Charging.** Time is charged in microseconds from the processor's clock.
  A thread that leaves before a tick is charged at least 1 ms, so it
  cannot run for free by always leaving just before the tick (D65).

### Stacks

| | |
|---|---|
| Threads | up to 256 (the core's process cap) |
| Stack | 32 KB each |
| Guard | 32 KB unmapped below each stack, so a large frame cannot step over it |
| Location | their own region of the kernel's address space |
| After a thread ends | its stack is wiped once the processor is off it (D58), and its deepest use recorded |

## Invariants

- At most one thread is Running, and it is the one whose stack is in use.
- The manager's invariants (see [Scheduler core](scheduler-core.md#invariants))
  hold after every step; `threads::check` runs them for the thread tests.
- A slot's handle carries a generation, so a stale handle to an ended
  thread cannot reach the slot's next owner.

## Failure modes

| Failure | Result |
|---|---|
| No free slot, or no memory for a stack | `spawn` is refused; a program start becomes `NoMemory` |
| A thread overruns its stack | It hits the guard; the kernel reports the fault and stops (D63) |
| A thread panics | The whole machine stops with a report (D48, D63) |
| A lock is taken twice | Panic: a kernel bug, never silently tolerated |

## Security

Thread limits and stack guards back attacks A4 (stack overflow) and C5
(using up the machine) in [SECURITY.md](../../SECURITY.md#threads-b4).
Pausing interrupts in printing was rejected because typed input would be
lost; printing waits its turn instead, except crash reports (D65).

## Tests

`threads_share_the_processor_and_keep_out_of_each_others_way`,
`a_crash_in_one_thread_stops_the_machine`, and their PC versions
(`test-threads`, `test-thread-panic`, `test-thread-overflow` features), in
`minios-host/tests/kernel_boot.rs` and `pc_boot.rs`.

## Limitations

- One core. The other cores are parked at boot.
- No priority for interrupt-driven threads beyond CFS's normal behaviour.

## Decisions

D61 to D65, D108.
