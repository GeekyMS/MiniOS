// MiniOS binary entry point. Grows into the local demo runner and REPL
// across the milestones; for now it just dispatches `demo <name>`.
use minios::manager::{Manager, TickOutcome};
use minios::process::{Backend, ExitInfo};
use minios::sim::Sim;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["demo", "table"] => demo_table(),
        ["demo", "sched"] => demo_sched(),
        _ => {
            eprintln!("usage: minios demo <table|sched>");
            std::process::exit(1);
        }
    }
}

fn backend() -> Backend {
    Backend::Simulated {
        burst_ms: 100,
        remaining_ms: 100,
    }
}

fn print_state(m: &Manager, label: &str) {
    println!("-- {label} --");
    for p in m.snapshot() {
        println!("  id={} name={} state={:?}", p.id, p.name, p.state);
    }
    println!("  queue: {:?}  running: {:?}", m.queue_order(), m.running());
    if let Err(e) = m.check_invariants() {
        println!("  INVARIANT VIOLATION: {e}");
    }
}

/// The M2 exit-criterion demo: add A, B, C, D; remove B while queued;
/// try to enqueue A again (rejected, already queued); dispatch; preempt;
/// exit C; try to resume C (rejected, C is Exited).
fn demo_table() {
    let mut m = Manager::new();

    let a = m.add("A", 0, backend(), 0).unwrap();
    let _b = m.add("B", 0, backend(), 0).unwrap();
    let c = m.add("C", 0, backend(), 0).unwrap();
    let _d = m.add("D", 0, backend(), 0).unwrap();
    print_state(&m, "after add A, B, C, D");

    let removed = m.remove(_b);
    println!("remove(B) while queued -> removed={}", removed.is_some());
    print_state(&m, "after remove(B)");

    // A is already Ready (and therefore already queued). `add` always
    // assigns a fresh id, so re-queuing the same process has to go
    // through `resume` instead -- and the state machine itself rejects
    // it, since Ready -> Ready isn't a legal transition.
    let requeue_attempt = m.resume(a, 5);
    println!(
        "resume(A) while already queued -> rejected={}",
        requeue_attempt.is_err()
    );

    let dispatched = m.dispatch_next(0);
    println!("dispatch_next -> {dispatched:?}");
    print_state(&m, "after dispatch");

    let preempted = m.preempt(10);
    println!("preempt -> {preempted:?}");
    print_state(&m, "after preempt");

    m.mark_exited(
        c,
        ExitInfo {
            code: Some(0),
            signal: None,
            at_ms: 20,
        },
    )
    .unwrap();
    print_state(&m, "after C exits");

    let resume_result = m.resume(c, 30);
    println!("resume(C) after exit -> {:?}", resume_result.is_ok());
    print_state(&m, "final");
}

/// Drives three jobs through the FIFO scheduler with the simulation clock
/// and prints when each finishes plus the metrics.
fn demo_sched() {
    let mut sim = Sim::new(Manager::new(), 1);
    println!("scheduler: {}", sim.manager().scheduler_name());
    for (name, burst) in [("A", 30), ("B", 10), ("C", 20)] {
        sim.spawn(name, 0, burst).unwrap();
    }

    while !sim.manager().is_idle() {
        let outcome = sim.step().unwrap();
        if let TickOutcome::Exited(id) = outcome {
            println!("t={:>3}ms  {id} exited", sim.now_ms());
        }
    }

    let m = sim.metrics();
    println!(
        "{:<4} {:>5} {:>5} {:>11} {:>9}",
        "name", "cpu", "wait", "turnaround", "response"
    );
    for p in &m.procs {
        println!(
            "{:<4} {:>5} {:>5} {:>11} {:>9}",
            p.name, p.cpu_ms, p.wait_ms, p.turnaround_ms, p.response_ms
        );
    }
    println!(
        "avg wait={}ms turnaround={}ms response={}ms",
        m.avg_wait_ms, m.avg_turnaround_ms, m.avg_response_ms
    );
}
