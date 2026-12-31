# Scheduler core

## Purpose

`minios-core` decides which process runs next. It holds the process table,
three scheduling policies (FIFO, Round Robin, CFS), per-process accounting,
and the `Executor` interface through which a driver carries out its
decisions. It never reads a clock or touches hardware: a driver passes time
and events in as arguments (D1).

Three drivers use it:

| Driver | Where | What a "process" is |
|---|---|---|
| `Sim` | `minios-host/src/sim.rs` | Simulated, with a burst the manager counts down |
| `RealtimeDriver` + `OsExecutor` | `minios-host/src/realtime.rs`, `os_executor.rs` | A real macOS `worker` process, stopped and resumed with signals |
| The kernel's threads | `kernel/src/threads.rs` | A kernel thread, switched by the kernel (see [Threads](threads.md)) |

The first two are Part 1 of the project, a macOS program; the kernel
reuses the same core (D29, D61), which gained only what the kernel needed,
such as a manager built from named types (D65).

## Source

| File | Contents |
|---|---|
| [`manager.rs`](../../minios-core/src/manager.rs) | `Manager`: the only writer of the table, the queue and the running slot |
| [`process_table.rs`](../../minios-core/src/process_table.rs) | `ProcessTable`: owns every `ProcessRecord`, hands out ids, caps the count (256 by default, D42) |
| [`process.rs`](../../minios-core/src/process.rs) | `ProcessRecord`, the state machine, nice values (-5 to 5) and weights |
| [`scheduler.rs`](../../minios-core/src/scheduler.rs) | The `Scheduler` trait, FIFO and Round Robin |
| [`cfs.rs`](../../minios-core/src/cfs.rs) | CFS |
| [`indexed_heap.rs`](../../minios-core/src/indexed_heap.rs) | The min-heap CFS queues on, with removal by id |
| [`ready_queue.rs`](../../minios-core/src/ready_queue.rs) | The linked queue FIFO and Round Robin use |
| [`stats.rs`](../../minios-core/src/stats.rs) | Wait, turnaround and response times |
| [`executor.rs`](../../minios-core/src/executor.rs) | The `Executor` trait, and `FakeExecutor` for tests |

## Design

### Policies

| Policy | Queue | Preempts when |
|---|---|---|
| FIFO | linked list | never |
| Round Robin | linked list | the slice (a constructor argument) is used up |
| CFS | indexed min-heap on `(vruntime, arrival)` | the process has run its slice, or, after the minimum granularity, its vruntime is more than a slice ahead of the leftmost queued process (D14) |

CFS details (D11 to D15):

- `vruntime` advances by `ran_ms * 1000 * 1024 / weight`: virtual
  microseconds, so a heavy process's increment does not round to 0 at a
  1 ms tick (D15).
- The period is `max(target_latency, n * min_granularity)`; a process's
  slice is `max(min_granularity, period * weight / total_weight)`.
- A process that becomes Ready gets `vruntime = max(vruntime,
  min_vruntime)`, so one that slept long cannot monopolize the processor
  when it returns (D13).
- Ties break in arrival order, so CFS with equal weights behaves like Round
  Robin (D12).
- Defaults: 20 ms target latency, 2 ms minimum granularity. The kernel uses
  60 ms and 10 ms, matching its 10 ms tick (D62).

### Errors, not panics

The core returns errors instead of panicking (D41): an invalid state
transition, a full table, an invalid nice value, a bad configuration. The
kernel relies on this: a panic there would stop the machine (D48).

The diagrams below show the Part 1 drivers; the kernel's use is in
[Threads](threads.md).

### Organization

The dashed line is the portability boundary (decision D1): everything
inside the core only receives time as an argument. Only the driver knows
what "now" is.

```mermaid
flowchart TB
    subgraph OUTER["Driver layer (owns the clock and the OS, not kernel-portable)"]
        MAIN["main.rs<br/>demo table, sched, compare,<br/>weights, real"]
        SIM["sim.rs: Sim<br/>simulated clock, simulated processes"]
        RT["realtime.rs: RealtimeDriver<br/>wall clock, sleeps one tick,<br/>stop flag (Ctrl-C)"]
        OSX["os_executor.rs: OsExecutor<br/>SIGSTOP / SIGCONT / SIGKILL<br/>waitpid, process groups,<br/>kills children on drop"]
        MAIN --> SIM
        MAIN --> RT
    end

    subgraph OS["Operating system"]
        WORKERS["src/bin/worker.rs<br/>real worker processes<br/>stop themselves, then burn CPU-ms"]
    end

    subgraph CORE["Core (no clock, threads or I/O)"]
        MGR["manager.rs: Manager<br/>the only writer of table, queue, running<br/>add, dispatch_next, tick, preempt,<br/>suspend, resume, mark_exited, remove,<br/>metrics, check_invariants"]

        subgraph OWNED["Owned by Manager"]
            TABLE["process_table.rs: ProcessTable<br/>BTreeMap of ProcId to ProcessRecord<br/>single owner of every record<br/>validates nice, hands out ids"]
            STATS["stats.rs: Stats per ProcId<br/>created, first_run, cpu, finished<br/>wait, turnaround, response"]
            RUN["running: Option of ProcId"]
            SCHED["Box of dyn Scheduler"]
            EXEC["Option of Box dyn Executor"]
        end

        subgraph POLICY["scheduler.rs: policies behind the trait"]
            TRAIT["trait Scheduler<br/>enqueue, dequeue, pick_next,<br/>on_tick, queued"]
            FIFO["FifoScheduler"]
            RR["RoundRobinScheduler<br/>fixed slice, constructor arg"]
            CFS["CfsScheduler<br/>vruntime, weighted slices,<br/>min_vruntime clamp"]
            TRAIT -.implemented by.-> FIFO
            TRAIT -.implemented by.-> RR
            TRAIT -.implemented by.-> CFS
        end

        RQ["ready_queue.rs: ReadyQueue<br/>hand-written linked list<br/>of ProcId and key"]
        HEAP["indexed_heap.rs: IndexedHeap<br/>min-heap on (vruntime, arrival)<br/>+ id to position map<br/>remove by id in O(log n)"]
        REC["process.rs: ProcessRecord<br/>state, nice, weight, vruntime, backend<br/>ProcState machine, nice_to_weight table"]
        XT["executor.rs: trait Executor<br/>spawn, resume, stop, kill,<br/>poll_exit, running<br/>+ FakeExecutor for tests"]
        EXEC --> XT
        MET["Metrics<br/>per-process and integer averages"]

        MGR --> TABLE
        MGR --> STATS
        MGR --> RUN
        MGR --> SCHED
        MGR --> EXEC
        SCHED --> TRAIT
        FIFO --> RQ
        RR --> RQ
        CFS --> HEAP
        TABLE --> REC
        STATS --> MET
    end

    SIM -- "now_ms, dt_ms as arguments" --> MGR
    RT -- "now_ms, dt_ms as arguments" --> MGR
    MGR -- "TickOutcome" --> SIM
    MGR -- "TickOutcome" --> RT
    OSX -. "implements" .-> XT
    OSX -- "signals, waitpid" --> WORKERS
```

### One simulation step

What `Sim::step` does each tick. The scheduler only votes on preemption
after the manager has charged the CPU time.

```mermaid
sequenceDiagram
    participant S as Sim (clock)
    participant M as Manager
    participant P as Scheduler
    participant T as ProcessTable and Stats

    S->>M: running()?
    alt CPU is free
        S->>M: dispatch_next(now)
        M->>P: pick_next()
        P-->>M: ProcId
        M->>T: transition Ready to Running, set first_run
    end
    S->>S: now += tick
    S->>M: tick(now, dt)
    alt nothing running
        M-->>S: Idle
    else running
        M->>T: burst -= ran, cpu += ran, vruntime += ran*1000*1024/weight
        alt burst used up
            M->>T: transition to Exited, set finished_ms
            M->>P: dequeue(id)
            M-->>S: Exited(id)
        else burst left
            M->>P: on_tick(record, ran)
            alt scheduler says preempt
                M->>T: transition Running to Ready
                M->>P: enqueue(record, now)
                M-->>S: Preempted(id)
            else keep running
                M-->>S: Ran(id)
            end
        end
    end
```

### The same step with a real process

The manager's decisions are the same; the executor turns them into
signals. A real process is charged the wall-clock interval, and its exit is
found by polling `waitpid`.

```mermaid
sequenceDiagram
    participant D as RealtimeDriver
    participant M as Manager
    participant P as Scheduler
    participant X as OsExecutor
    participant W as worker process

    Note over X,W: spawn: worker stops itself (SIGSTOP), executor waits until it has
    D->>M: dispatch_next(t0)
    M->>P: pick_next()
    M->>X: resume(handle)
    X->>W: SIGCONT
    D->>D: sleep one tick
    D->>M: tick(t1, t1 - t0)
    M->>M: charge cpu and vruntime for the interval
    M->>X: poll_exit(handle)
    X->>W: waitpid(WNOHANG)
    alt worker has exited
        X-->>M: exit code or signal, process reaped
        M->>M: mark Exited, record status
    else still running
        M->>P: on_tick(record, ran)
        alt scheduler says preempt
            M->>X: stop(handle)
            X->>W: SIGSTOP, then wait until stopped
            M->>P: enqueue(record)
        end
    end
```

Each poll of a worker that is still alive also re-sends SIGCONT. macOS can
lose a SIGCONT that arrives just after the process reported a stop, which
leaves a worker asleep while the manager believes it is running, and an extra
SIGCONT wakes it (D24).

Cleanup paths: `Manager::kill` and `remove` send SIGKILL and reap;
`Manager::shutdown` kills everything still alive; and `OsExecutor` kills
and reaps any remaining child when it is dropped, including on a panic.

### Process state machine

Whitelisted in `ProcessRecord::transition`. Anything not drawn here is
rejected, including Ready to Ready and Stopped to Running.

```mermaid
stateDiagram-v2
    [*] --> Ready: add
    Ready --> Running: dispatch_next
    Running --> Ready: preempt
    Ready --> Stopped: suspend
    Running --> Stopped: suspend
    Stopped --> Ready: resume
    Ready --> Exited: mark_exited
    Running --> Exited: burst used up
    Stopped --> Exited: mark_exited
    Exited --> [*]
```

## Invariants

```mermaid
flowchart LR
    subgraph Ownership
        T["ProcessTable<br/>owns ProcessRecord"]
        Q["Scheduler<br/>owns ready ids only (ProcId is Copy)"]
        ST["Manager<br/>owns Stats map and running slot"]
    end
    T --- I1["I1: every queued id is in the table and Ready"]
    Q --- I2["I2: no id queued twice"]
    ST --- I3["I3: at most one Running,<br/>and it matches the running slot"]
    T --- I4["I4: Exited is never queued or running"]
    ST --- I5["I5: stats and table hold the same ids"]
    ST --- I6["I6: cpu charged + remaining = burst<br/>(simulated processes)"]
    X["Executor"] --- I7["I7: a real process runs exactly when<br/>its record is Running; Exited means reaped"]
```

Each scheduler also checks its own bookkeeping through
`Scheduler::check_invariants` (the CFS heap property, the id-to-position map,
and that the queued weight total matches), which `Manager::check_invariants`
calls first.

Order of operations that keeps I1 true: `add` inserts into the table before
queueing, and `remove` dequeues before removing from the table.

`Manager::check_invariants` runs in the tests after every step; the kernel
can run it too (`threads::check`, used by the thread tests).

## Failure modes

- **Real processes (Part 1):** a worker that dies is found by polling
  `waitpid` each tick (D20). macOS can lose a `SIGCONT`, so running workers
  are nudged every tick (D24). Every path that drops the executor kills
  and reaps its children, including a panic (D21).
- **Kernel:** a full table refuses the new thread, which refuses the
  program start (`NoMemory`). No core error is ignored.

## Security

The core is the trusted base of scheduling: it runs inside the kernel. Its
constraints (no `unsafe`, no `std`, no third-party code, no panics) are
listed in [Architecture](../architecture.md#engineering-rules). Resource
caps on processes (C5) are in [SECURITY.md](../../SECURITY.md).

## Tests

- `minios-core` unit tests: every policy, the heap, the table, the state
  machine, invariants, a fork bomb stopping at the cap.
- `minios-host/tests/scheduling.rs`: who runs when, under each policy.
- `minios-host/tests/real_processes.rs`: real workers, with leak checks.

## Limitations

- One processor: the core schedules a single run queue.
- Classic CFS only; no sleeper bonus, no EEVDF (D11).

## Decisions

D1 to D24 (Part 1), D29, D41, D42, D61, D62, D65.
