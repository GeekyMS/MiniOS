// Integration tests that run real `worker` processes. Every test either
// finishes all its workers or kills them, and checks the OS no longer has
// them (no strays, no zombies).
use std::sync::atomic::AtomicBool;

use minios_core::cfs::CfsScheduler;
use minios_core::executor::Executor;
use minios_core::manager::{Manager, TickOutcome};
use minios_core::process::{Backend, ProcId, ProcState};
use minios_core::scheduler::{FifoScheduler, RoundRobinScheduler, Scheduler};
use minios_host::os_executor::OsExecutor;
use minios_host::realtime::{RealtimeDriver, RunEnd};
use nix::errno::Errno;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

const WORKER: &str = env!("CARGO_BIN_EXE_worker");
const TICK_MS: u64 = 5;
const LIMIT_MS: u64 = 20_000;
/// A run that makes no progress this long is a stall, not slowness.
const STALL_MS: u64 = 10_000;

fn driver(sched: Box<dyn Scheduler>) -> (RealtimeDriver, OsExecutor) {
    let exec = OsExecutor::new(WORKER);
    let manager = Manager::with_executor(sched, Box::new(exec.clone()));
    (RealtimeDriver::new(manager, TICK_MS), exec)
}

/// True if the OS has no process (not even an unreaped zombie) with this pid.
fn gone(pid: u32) -> bool {
    kill(Pid::from_raw(pid as i32), None) == Err(Errno::ESRCH)
}

fn ps_line(pid: u32) -> String {
    let out = std::process::Command::new("ps")
        .args([
            "-o",
            "stat=,time=,etime=,pri=,nice=,wchan=",
            "-p",
            &pid.to_string(),
        ])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// True once the process is a zombie (exited, not yet reaped), or false if
/// that has not happened within `limit`.
fn becomes_zombie(pid: u32, limit: std::time::Duration, nudge: &mut dyn FnMut()) -> bool {
    let deadline = std::time::Instant::now() + limit;
    while std::time::Instant::now() < deadline {
        if ps_line(pid).starts_with('Z') {
            return true;
        }
        nudge();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    false
}

/// Block until the OS reports the process has exited (it shows as a zombie
/// until we reap it). Waiting for the event, not a fixed time, keeps these
/// tests correct on a loaded machine. If it never happens, run a small
/// experiment before failing: re-send SIGCONT and see whether that wakes
/// it, which separates "starved" from "the first SIGCONT had no effect".
///
/// `nudge` stands in for what the driver does on every tick (see
/// `OsExecutor::nudge`): these tests wait passively, and without it a lost
/// SIGCONT would hang them.
fn wait_until_exited(pid: u32, mut nudge: impl FnMut()) {
    if becomes_zombie(pid, std::time::Duration::from_secs(12), &mut nudge) {
        return;
    }
    let before = ps_line(pid);
    let _ = kill(Pid::from_raw(pid as i32), Signal::SIGCONT);
    let recovered = becomes_zombie(pid, std::time::Duration::from_secs(3), &mut || {});
    panic!(
        "worker {pid} never exited within 12 s. \
         ps [stat time etime pri nice wchan] before re-sending SIGCONT: {before:?}; \
         exited after re-sending SIGCONT: {recovered}; ps now: {:?}",
        ps_line(pid)
    );
}

/// Why a run did not finish: the manager's view next to the OS's view of
/// each worker, so a stall is diagnosable instead of just "timed out".
fn describe_stall(d: &RealtimeDriver, exec: &OsExecutor, pids: &[u32]) -> String {
    let os: Vec<String> = pids
        .iter()
        .map(|p| {
            let out = std::process::Command::new("ps")
                .args([
                    "-o",
                    "stat=,time=,etime=,pri=,nice=,wchan=",
                    "-p",
                    &p.to_string(),
                ])
                .output()
                .unwrap();
            format!(
                "{p}:[stat time etime pri nice wchan]={:?}",
                String::from_utf8_lossy(&out.stdout).trim()
            )
        })
        .collect();
    format!(
        "manager running={:?} queue={:?} snapshot={:?}; executor tracks {:?}; OS says {os:?}",
        d.manager().running(),
        d.manager().queue_order(),
        d.manager().snapshot(),
        exec.pids(),
    )
}

fn exit_info(d: &RealtimeDriver, id: ProcId) -> (Option<i32>, Option<i32>) {
    match d.manager().record(id).unwrap().state {
        ProcState::Exited(info) => (info.code, info.signal),
        other => panic!("expected Exited, got {other:?}"),
    }
}

#[test]
fn fifo_runs_real_workers_to_completion_in_order() {
    let (mut d, exec) = driver(Box::new(FifoScheduler::new()));
    let a = d.spawn_worker("a", 0, 60).unwrap();
    let b = d.spawn_worker("b", 0, 30).unwrap();
    let c = d.spawn_worker("c", 0, 40).unwrap();
    let pids = exec.pids();
    assert_eq!(pids.len(), 3);

    let end = d.run_until_idle(LIMIT_MS, &AtomicBool::new(false)).unwrap();

    assert_eq!(end, RunEnd::Finished);
    for id in [a, b, c] {
        assert_eq!(exit_info(&d, id), (Some(0), None), "worker should exit 0");
    }
    let finished = |id| d.manager().stats(id).unwrap().finished_ms.unwrap();
    assert!(finished(a) < finished(b) && finished(b) < finished(c));
    // Each worker was charged about the CPU time it burned. The worker
    // measures whole ms, so it can use up to ~1 ms less than asked.
    assert!(d.manager().stats(a).unwrap().cpu_ms + 3 >= 60);
    assert!(d.manager().stats(b).unwrap().cpu_ms + 3 >= 30);
    assert!(d.manager().check_invariants().is_ok());
    assert!(pids.into_iter().all(gone), "workers must be reaped");
    assert!(exec.pids().is_empty());
}

#[test]
fn round_robin_preempts_real_workers_and_they_still_finish() {
    let (mut d, exec) = driver(Box::new(RoundRobinScheduler::new(25).unwrap()));
    let a = d.spawn_worker("a", 0, 100).unwrap();
    let b = d.spawn_worker("b", 0, 100).unwrap();
    let pids = exec.pids();

    let mut preempts = 0;
    while !d.manager().is_idle() {
        if let TickOutcome::Preempted(_) = d.step().unwrap() {
            preempts += 1;
        }
        assert!(d.manager().check_invariants().is_ok());
        assert!(d.now_ms() < LIMIT_MS, "took too long");
    }

    assert!(preempts >= 2, "only {preempts} preemptions");
    assert_eq!(exit_info(&d, a), (Some(0), None));
    assert_eq!(exit_info(&d, b), (Some(0), None));
    assert!(pids.into_iter().all(gone));
}

#[test]
fn cfs_gives_a_heavier_real_worker_more_cpu() {
    let (mut d, exec) = driver(Box::new(CfsScheduler::default()));
    let heavy = d.spawn_worker("heavy", -5, 100_000).unwrap();
    let light = d.spawn_worker("light", 5, 100_000).unwrap();
    let pids = exec.pids();

    // Run for about a second, then stop and clean up.
    let stop = AtomicBool::new(false);
    let end = d.run_until_idle(1_000, &stop).unwrap();

    assert_eq!(end, RunEnd::TimedOut);
    let cpu = |id| d.manager().stats(id).unwrap().cpu_ms;
    assert!(
        cpu(heavy) > 3 * cpu(light),
        "heavy {} ms vs light {} ms",
        cpu(heavy),
        cpu(light)
    );
    assert!(pids.into_iter().all(gone), "timeout must kill the workers");
}

#[test]
fn the_stop_flag_interrupts_the_run_and_kills_everything() {
    let (mut d, exec) = driver(Box::new(FifoScheduler::new()));
    let a = d.spawn_worker("a", 0, 100_000).unwrap();
    d.spawn_worker("b", 0, 100_000).unwrap();
    let pids = exec.pids();

    let end = d.run_until_idle(LIMIT_MS, &AtomicBool::new(true)).unwrap();

    assert_eq!(end, RunEnd::Interrupted);
    assert_eq!(exit_info(&d, a).1, Some(9)); // SIGKILL
    assert!(pids.into_iter().all(gone));
    assert!(d.manager().check_invariants().is_ok());
}

#[test]
fn killing_a_running_worker_reports_sigkill_and_reaps_it() {
    let (mut d, exec) = driver(Box::new(FifoScheduler::new()));
    let a = d.spawn_worker("a", 0, 100_000).unwrap();
    let pids = exec.pids();
    for _ in 0..5 {
        d.step().unwrap();
    }
    assert_eq!(d.manager().running(), Some(a));

    let now = d.now_ms();
    d.manager_mut().kill(a, now).unwrap();

    assert_eq!(exit_info(&d, a), (None, Some(9)));
    assert!(pids.into_iter().all(gone));
    assert!(d.manager().check_invariants().is_ok());
}

#[test]
fn suspended_worker_is_stopped_and_resumes_to_finish() {
    let (mut d, exec) = driver(Box::new(FifoScheduler::new()));
    // WHY: long enough to be still running after four steps on a slow,
    // busy machine; with 80 ms, CI's runner finished it first.
    let a = d.spawn_worker("a", 0, 400).unwrap();
    let pids = exec.pids();
    for _ in 0..4 {
        d.step().unwrap();
    }
    d.manager_mut().suspend(a).unwrap();
    let cpu_when_suspended = d.manager().stats(a).unwrap().cpu_ms;

    // While suspended it must not run, so nothing gets charged.
    for _ in 0..10 {
        d.step().unwrap();
    }
    assert_eq!(d.manager().stats(a).unwrap().cpu_ms, cpu_when_suspended);
    assert!(d.manager().check_invariants().is_ok());

    let now = d.now_ms();
    d.manager_mut().resume(a, now).unwrap();
    let deadline = d.now_ms() + STALL_MS;
    while !d.manager().is_idle() && d.now_ms() < deadline {
        d.step().unwrap();
    }
    assert!(
        d.manager().is_idle(),
        "stalled: {}",
        describe_stall(&d, &exec, &pids)
    );
    assert_eq!(exit_info(&d, a), (Some(0), None));
    assert!(pids.into_iter().all(gone));
}

#[test]
fn dropping_the_executor_kills_workers_that_are_still_alive() {
    let exec = OsExecutor::new(WORKER);
    let mut manager =
        Manager::with_executor(Box::new(FifoScheduler::new()), Box::new(exec.clone()));
    manager.add_external("a", 0, 100_000, 0).unwrap();
    manager.add_external("b", 0, 100_000, 0).unwrap();
    manager.dispatch_next(0); // one running, one stopped
    let pids = exec.pids();
    assert_eq!(pids.len(), 2);
    assert!(pids.iter().all(|&p| !gone(p)));

    drop(manager);
    drop(exec); // last owner: its Drop kills and reaps

    assert!(pids.into_iter().all(gone));
}

#[test]
fn a_missing_worker_binary_is_an_error_not_a_hang() {
    let exec = OsExecutor::new("/nonexistent/minios-worker");
    let mut manager = Manager::with_executor(Box::new(FifoScheduler::new()), Box::new(exec));
    assert!(manager.add_external("a", 0, 10, 0).is_err());
    assert!(manager.snapshot().is_empty());
}

// Regression: a worker that finishes just before it is preempted used to be
// recorded as "lost" (no exit code). The exit is reaped while waiting for
// the stop, so the next resume must not try to signal a pid that is gone.
// A 1 ms burst plus a sleep forces that exact order of events.
#[test]
fn a_worker_that_finishes_before_it_is_stopped_still_reports_exit_zero() {
    let mut exec = OsExecutor::new(WORKER);
    let h = exec.spawn(1).unwrap();
    exec.resume(h).unwrap();
    let pid = exec.pid_of(h).unwrap();
    let mut nudger = exec.clone();
    wait_until_exited(pid, || nudger.nudge(h)); // it exits (now a zombie)

    exec.stop(h).unwrap(); // reaps the exit while waiting
    assert_eq!(exec.running(h), Some(false));
    exec.resume(h).unwrap(); // must not fail on the reaped pid
    let pid = exec.pid_of(h);
    let exit = exec.poll_exit(h).unwrap().unwrap_or_else(|| {
        let ps = std::process::Command::new("ps")
            .args([
                "-o",
                "stat=,time=,etime=,pri=,nice=,wchan=",
                "-p",
                &format!("{}", pid.unwrap()),
            ])
            .output()
            .unwrap();
        panic!(
            "exit should be pending; OS says {:?}",
            String::from_utf8_lossy(&ps.stdout).trim()
        );
    });

    assert_eq!((exit.code, exit.signal), (Some(0), None));
    assert_eq!(exec.running(h), None);
}

#[test]
fn preempting_a_worker_that_already_finished_does_not_lose_it() {
    let exec = OsExecutor::new(WORKER);
    let mut m = Manager::with_executor(Box::new(FifoScheduler::new()), Box::new(exec.clone()));
    let a = m.add_external("a", 0, 1, 0).unwrap();
    m.dispatch_next(0);
    let pid = exec.pids()[0];
    let handle = match m.record(a).unwrap().backend {
        Backend::External { handle } => handle,
        _ => unreachable!(),
    };
    let mut nudger = exec.clone();
    wait_until_exited(pid, || nudger.nudge(handle)); // it exits (now a zombie)

    m.preempt(10); // the stop discovers the exit; the process is re-queued
    assert!(m.check_invariants().is_ok());
    assert_eq!(m.dispatch_next(11), Some(a)); // resume must succeed
    assert_eq!(m.tick(12, 1), Ok(TickOutcome::Exited(a)));

    match m.record(a).unwrap().state {
        ProcState::Exited(info) => assert_eq!((info.code, info.signal), (Some(0), None)),
        other => panic!("expected Exited, got {other:?}"),
    }
    assert!(m.check_invariants().is_ok());
    assert!(exec.pids().is_empty());
}

// Regression: waiting for a worker to stop used to block forever. A program
// that never stops itself (here `sleep`) must now fail within the timeout,
// and must not be left running.
#[test]
fn a_program_that_never_stops_is_an_error_after_the_timeout_and_is_killed() {
    let mut exec =
        OsExecutor::new("/bin/sleep").with_stop_timeout(std::time::Duration::from_millis(300));
    let started = std::time::Instant::now();

    // The "burst" becomes sleep's argument. Using this test process's own
    // pid makes it unique, so the check below cannot match a `sleep`
    // started by another test run at the same time.
    let unique = u64::from(std::process::id());
    let result = exec.spawn(unique);

    assert!(result.is_err());
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert!(exec.pids().is_empty());
    let leftover = std::process::Command::new("pgrep")
        .args(["-f", &format!("^/bin/sleep {unique}$")])
        .output()
        .unwrap();
    assert!(
        leftover.stdout.is_empty(),
        "the stuck process was not killed"
    );
}

// Regression for the lost-SIGCONT race. On a loaded Mac, about 1 in 700
// freshly spawned workers sleeps with 0 CPU time after its first SIGCONT is
// swallowed, while the manager believes it is running; a second SIGCONT wakes
// it at once (captured 8 times in 3000 runs). The race cannot be forced, but
// its result can: stopping a worker behind the executor's back leaves the same
// state (the executor says "running", the OS says "stopped"). The manager's
// next tick must notice and wake it, because `poll_exit` re-sends SIGCONT.
#[test]
fn a_running_worker_that_is_found_stopped_is_woken_by_the_next_tick() {
    let exec = OsExecutor::new(WORKER);
    let mut m = Manager::with_executor(Box::new(FifoScheduler::new()), Box::new(exec.clone()));
    let a = m.add_external("a", 0, 50, 0).unwrap(); // needs 50 CPU-ms
    let pid = exec.pids()[0];
    m.dispatch_next(0);

    // Stop it behind the executor's back, and wait until that has happened.
    kill(Pid::from_raw(pid as i32), Signal::SIGSTOP).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !ps_line(pid).starts_with('T') {
        assert!(
            std::time::Instant::now() < deadline,
            "SIGSTOP never took effect"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(m.running(), Some(a)); // the manager still thinks it is running

    // Ticking must wake it, and it must then finish normally.
    let started = std::time::Instant::now();
    while m.running().is_some() && started.elapsed() < std::time::Duration::from_secs(5) {
        std::thread::sleep(std::time::Duration::from_millis(5));
        m.tick(started.elapsed().as_millis() as u64, 5).unwrap();
    }

    assert!(
        m.running().is_none(),
        "worker stayed stopped; ps = {:?}",
        ps_line(pid)
    );
    match m.record(a).unwrap().state {
        ProcState::Exited(info) => assert_eq!((info.code, info.signal), (Some(0), None)),
        other => panic!("expected Exited, got {other:?}"),
    }
    assert!(exec.pids().is_empty());
}
