# MiniOS architecture

Diagrams for the code as of the real-processes milestone. Open this file
with the Markdown preview in VS Code to see them rendered.

Since B0 the code is three crates. The "Core" box below is `minios-core`,
the "Driver layer" and the worker are `minios-host`, and `kernel` will be a
second driver for the same core. `FakeExecutor` is compiled for tests only.

## 1. System organization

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

## 2. One simulation step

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
        M->>T: burst -= ran, cpu += ran, vruntime += ran*1024/weight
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

## 2b. The same step with a real process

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

## 3. Process state machine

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

## 4. Who owns what, and the invariants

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
