// MiniOS binary entry point. Grows into the local demo runner and REPL
// across the milestones; for now it just dispatches `demo <name>`.
use minios_core::cfs::CfsScheduler;
use minios_core::manager::{Manager, TickOutcome};
use minios_core::process::{Backend, ExitInfo};
use minios_core::scheduler::{FifoScheduler, RoundRobinScheduler, Scheduler};
use minios_host::os_executor::OsExecutor;
use minios_host::realtime::{RealtimeDriver, RunEnd};
use minios_host::sim::Sim;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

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
        ["demo", "compare"] => demo_compare(),
        ["demo", "weights"] => demo_weights(),
        ["demo", "real"] => demo_real("cfs"),
        ["demo", "real", policy] => demo_real(policy),
        _ => {
            eprintln!("usage: minios demo <table|sched|compare|weights|real [fifo|rr|cfs]>");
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

/// Runs the same jobs under FIFO, Round Robin and CFS and prints the
/// metrics side by side.
fn demo_compare() {
    let jobs = [("A", 30), ("B", 10), ("C", 20), ("D", 5)];
    let policies: Vec<Box<dyn Scheduler>> = vec![
        Box::new(FifoScheduler::new()),
        Box::new(RoundRobinScheduler::new(10).unwrap()),
        Box::new(CfsScheduler::default()),
    ];

    println!("jobs (all arrive at t=0): {jobs:?}\n");
    println!(
        "{:<12} {:>9} {:>11} {:>9} {:>9} {:>10}",
        "policy", "avg wait", "turnaround", "response", "finish", "preempts"
    );
    for sched in policies {
        let mut sim = Sim::new(Manager::with_scheduler(sched), 1);
        for (name, burst) in jobs {
            sim.spawn(name, 0, burst).unwrap();
        }
        let mut preempts = 0;
        while !sim.manager().is_idle() {
            if let TickOutcome::Preempted(_) = sim.step().unwrap() {
                preempts += 1;
            }
        }
        let m = sim.metrics();
        println!(
            "{:<12} {:>7}ms {:>9}ms {:>7}ms {:>7}ms {:>10}",
            sim.manager().scheduler_name(),
            m.avg_wait_ms,
            m.avg_turnaround_ms,
            m.avg_response_ms,
            sim.now_ms(),
            preempts
        );
    }
}

/// Two CPU hogs with different nice values under CFS: CPU share should
/// follow the weights.
fn demo_weights() {
    let mut sim = Sim::new(
        Manager::with_scheduler(Box::new(CfsScheduler::default())),
        1,
    );
    let heavy = sim.spawn("nice -5", -5, 1_000_000).unwrap();
    let mid = sim.spawn("nice  0", 0, 1_000_000).unwrap();
    let light = sim.spawn("nice +5", 5, 1_000_000).unwrap();
    for _ in 0..3_000 {
        sim.step().unwrap();
    }
    println!("after {} ms of CPU under CFS:", sim.now_ms());
    for id in [heavy, mid, light] {
        let r = sim.manager().record(id).unwrap();
        let cpu = sim.manager().stats(id).unwrap().cpu_ms;
        println!(
            "  {:<8} weight={:>4}  cpu={:>4}ms ({:>2}%)  vruntime={}us",
            r.name,
            r.weight,
            cpu,
            cpu * 100 / sim.now_ms(),
            r.vruntime
        );
    }
}

/// Runs real `worker` processes under a scheduling policy, in wall-clock
/// time. Ctrl-C stops the run and kills the workers cleanly.
fn demo_real(policy: &str) {
    let sched: Box<dyn Scheduler> = match policy {
        "fifo" => Box::new(FifoScheduler::new()),
        "rr" => Box::new(RoundRobinScheduler::new(50).unwrap()),
        "cfs" => Box::new(CfsScheduler::default()),
        other => {
            eprintln!("unknown policy {other:?}; use fifo, rr or cfs");
            std::process::exit(1);
        }
    };
    let worker = match OsExecutor::locate_worker() {
        Ok(path) => path,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };

    // The handler only sets a flag; the driver notices it, kills every
    // worker, and returns normally.
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    ctrlc::set_handler(move || flag.store(true, Ordering::SeqCst)).expect("install Ctrl-C handler");

    let exec = OsExecutor::new(worker);
    let manager = Manager::with_executor(sched, Box::new(exec.clone()));
    let mut driver = RealtimeDriver::new(manager, 10);
    println!(
        "scheduler: {}  (real processes, 10 ms ticks)",
        driver.manager().scheduler_name()
    );

    let jobs = [("A", 0, 300), ("B", 0, 100), ("C", 0, 200)];
    for (name, nice, burst) in jobs {
        let id = driver.spawn_worker(name, nice, burst).unwrap();
        println!("  spawned {name} (id {id}, needs {burst} cpu-ms)");
    }
    println!("  worker pids: {:?}\n", exec.pids());

    let mut preempts = 0;
    let end = loop {
        if driver.manager().is_idle() {
            break RunEnd::Finished;
        }
        if stop.load(Ordering::SeqCst) {
            let now = driver.now_ms();
            driver.manager_mut().shutdown(now);
            break RunEnd::Interrupted;
        }
        match driver.step().unwrap() {
            TickOutcome::Exited(id) => println!("t={:>4}ms  {id} exited", driver.now_ms()),
            TickOutcome::Preempted(_) => preempts += 1,
            _ => {}
        }
    };

    println!("\nfinished: {end:?}, {preempts} preemptions");
    let m = driver.metrics();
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
    println!("workers still tracked: {:?} (should be empty)", exec.pids());
}
