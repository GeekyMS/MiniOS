# MiniOS design decisions

One entry per decision. **Raza** = decided by Raza. **Delegated** = Raza
asked the agent to choose. **Default** = a small item the agent filled in
from the approved plan's proposal; change any of these freely.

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
**Still open:** which heap (`BinaryHeap` cannot remove an arbitrary id and
is not stable on ties; options are lazy deletion with a sequence number,
a `BTreeSet<(key, seq, ProcId)>`, or a hand-written indexed heap).

## D6. Simplified nice-to-weight table (Raza)
`NICE_MIN..=NICE_MAX` is -5..=5, using Linux's own weights for that slice
(nice 0 = 1024). `vruntime` advances by `ran * 1024 / weight`.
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
