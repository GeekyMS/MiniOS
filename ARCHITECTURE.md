# MiniOS architecture

Diagrams for the code as of the scheduler-layer milestone. Open this file
with the Markdown preview in VS Code to see them rendered.

## 1. System organization

The dashed line is the portability boundary (decision D1): everything
inside the core only receives time as an argument. Only the driver knows
what "now" is.

```mermaid
flowchart TB
    subgraph OUTER["Outer driver (owns the clock, not kernel-portable)"]
        MAIN["main.rs<br/>demo table, demo sched"]
        SIM["sim.rs: Sim<br/>now_ms, tick_ms<br/>spawn, step, run_until_idle"]
        MAIN --> SIM
    end

    subgraph CORE["Core (no clock, threads or I/O)"]
        MGR["manager.rs: Manager<br/>the only writer of table, queue, running<br/>add, dispatch_next, tick, preempt,<br/>suspend, resume, mark_exited, remove,<br/>metrics, check_invariants"]

        subgraph OWNED["Owned by Manager"]
            TABLE["process_table.rs: ProcessTable<br/>BTreeMap of ProcId to ProcessRecord<br/>single owner of every record<br/>validates nice, hands out ids"]
            STATS["stats.rs: Stats per ProcId<br/>created, first_run, cpu, finished<br/>wait, turnaround, response"]
            RUN["running: Option of ProcId"]
            SCHED["Box of dyn Scheduler"]
        end

        subgraph POLICY["scheduler.rs: policies behind the trait"]
            TRAIT["trait Scheduler<br/>enqueue, dequeue, pick_next,<br/>on_tick, queued"]
            FIFO["FifoScheduler (done)"]
            RR["RoundRobin (next)"]
            CFS["CFS + heap (later)"]
            TRAIT -.implemented by.-> FIFO
            TRAIT -.implemented by.-> RR
            TRAIT -.implemented by.-> CFS
        end

        RQ["ready_queue.rs: ReadyQueue<br/>hand-written linked list<br/>of ProcId and key"]
        REC["process.rs: ProcessRecord<br/>state, nice, weight, vruntime, backend<br/>ProcState machine, nice_to_weight table"]
        MET["Metrics<br/>per-process and integer averages"]

        MGR --> TABLE
        MGR --> STATS
        MGR --> RUN
        MGR --> SCHED
        SCHED --> TRAIT
        FIFO --> RQ
        TABLE --> REC
        STATS --> MET
    end

    SIM -- "now_ms, dt_ms as arguments" --> MGR
    MGR -- "TickOutcome" --> SIM

    classDef later stroke-dasharray: 4 3,opacity:0.7;
    class RR,CFS later;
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
    ST --- I6["I6: cpu charged + remaining = burst"]
```

Order of operations that keeps I1 true: `add` inserts into the table before
queueing, and `remove` dequeues before removing from the table.
