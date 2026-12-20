//! The schedulers driven by the simulator: who runs when, and for how long.
use minios_core::cfs::{CfsConfig, CfsScheduler};
use minios_core::manager::{Manager, TickOutcome};
use minios_core::process::ProcId;
use minios_core::scheduler::RoundRobinScheduler;
use minios_host::sim::Sim;

fn rr_sim(slice_ms: u64) -> Sim {
    Sim::new(
        Manager::with_scheduler(Box::new(RoundRobinScheduler::new(slice_ms).unwrap())),
        1,
    )
}

fn cfs_sim(cfg: CfsConfig) -> Sim {
    Sim::new(
        Manager::with_scheduler(Box::new(CfsScheduler::new(cfg).unwrap())),
        1,
    )
}

fn cpu(sim: &Sim, id: ProcId) -> u64 {
    sim.manager().stats(id).unwrap().cpu_ms
}

#[test]
fn round_robin_alternates_by_slice_and_matches_hand_computed_times() {
    // A=5, B=3, slice 2: A 0-2, B 2-4, A 4-6, B 6-7 (done), A 7-8 (done).
    let mut sim = rr_sim(2);
    let a = sim.spawn("A", 0, 5).unwrap();
    let b = sim.spawn("B", 0, 3).unwrap();
    let log = sim.run_until_idle(1_000).unwrap();

    let exits: Vec<ProcId> = log
        .iter()
        .filter_map(|o| match o {
            TickOutcome::Exited(id) => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(exits, vec![b, a]);

    let sa = sim.manager().stats(a).unwrap();
    let sb = sim.manager().stats(b).unwrap();
    assert_eq!(sa.turnaround_ms(), Some(8));
    assert_eq!(sa.wait_ms(), Some(3));
    assert_eq!(sa.response_ms(), Some(0));
    assert_eq!(sb.turnaround_ms(), Some(7));
    assert_eq!(sb.wait_ms(), Some(4));
    assert_eq!(sb.response_ms(), Some(2));
}

#[test]
fn round_robin_preempts_after_exactly_one_slice() {
    let mut sim = rr_sim(3);
    sim.spawn("A", 0, 10).unwrap();
    sim.spawn("B", 0, 10).unwrap();
    let outcomes: Vec<TickOutcome> = (0..4).map(|_| sim.step().unwrap()).collect();
    assert!(matches!(outcomes[0], TickOutcome::Ran(_)));
    assert!(matches!(outcomes[1], TickOutcome::Ran(_)));
    assert!(matches!(outcomes[2], TickOutcome::Preempted(_)));
    assert!(matches!(outcomes[3], TickOutcome::Ran(_)));
}

#[test]
fn a_lone_process_is_never_preempted() {
    let mut sim = rr_sim(2);
    sim.spawn("A", 0, 9).unwrap();
    let log = sim.run_until_idle(1_000).unwrap();
    assert!(log.iter().all(|o| !matches!(o, TickOutcome::Preempted(_))));
    assert_eq!(sim.now_ms(), 9);
}

#[test]
fn round_robin_keeps_invariants_with_suspend_and_resume() {
    let mut sim = rr_sim(2);
    let a = sim.spawn("A", 0, 8).unwrap();
    sim.spawn("B", 0, 8).unwrap();
    sim.spawn("C", 0, 8).unwrap();
    for step in 0..40 {
        if step == 3 {
            sim.manager_mut().suspend(a).unwrap();
        }
        if step == 12 {
            let now = sim.now_ms();
            sim.manager_mut().resume(a, now).unwrap();
        }
        sim.step().unwrap();
        assert!(sim.manager().check_invariants().is_ok());
    }
    assert!(sim.manager().is_idle());
}

#[test]
fn cpu_share_follows_weights_between_two_hogs() {
    let mut sim = cfs_sim(CfsConfig::default());
    let heavy = sim.spawn("heavy", -5, 1_000_000).unwrap();
    let light = sim.spawn("light", 5, 1_000_000).unwrap();
    for _ in 0..3_000 {
        sim.step().unwrap();
    }
    let (h, l) = (cpu(&sim, heavy), cpu(&sim, light));
    assert_eq!(h + l, 3_000);
    // Weights are 3121 : 335, about 9.3 : 1. Slices are whole ms and
    // the scheduler works in discrete turns, so allow some slack.
    let ratio = h as f64 / l as f64;
    assert!((7.0..12.0).contains(&ratio), "ratio was {ratio}");
    assert!(sim.manager().check_invariants().is_ok());
}

#[test]
fn equal_nice_processes_split_the_cpu_evenly() {
    let mut sim = cfs_sim(CfsConfig::default());
    let ids: Vec<ProcId> = (0..4)
        .map(|n| sim.spawn(format!("p{n}"), 0, 1_000_000).unwrap())
        .collect();
    for _ in 0..4_000 {
        sim.step().unwrap();
    }
    for id in ids {
        let c = cpu(&sim, id);
        assert!((950..=1_050).contains(&c), "cpu was {c}");
    }
}

#[test]
fn cfs_with_equal_nice_matches_round_robin_when_slices_match() {
    // Two processes, target latency 20 ms: CFS slice = 20 / 2 = 10 ms,
    // equal to the Round Robin slice. (With three processes that
    // finish at different times the two would differ on purpose: CFS
    // re-divides the period among whoever is still runnable, while
    // Round Robin's slice is fixed.)
    let run = |mut sim: Sim| {
        sim.spawn("A", 0, 25).unwrap();
        sim.spawn("B", 0, 25).unwrap();
        sim.run_until_idle(10_000).unwrap();
        sim.metrics()
    };
    let cfs = run(cfs_sim(CfsConfig {
        target_latency_ms: 20,
        min_granularity_ms: 2,
    }));
    let rr = run(Sim::new(
        Manager::with_scheduler(Box::new(RoundRobinScheduler::new(10).unwrap())),
        1,
    ));
    let key = |m: &minios_core::stats::Metrics| -> Vec<(u64, u64, u64)> {
        m.procs
            .iter()
            .map(|p| (p.wait_ms, p.turnaround_ms, p.response_ms))
            .collect()
    };
    assert_eq!(key(&cfs), key(&rr));
}

#[test]
fn cfs_re_divides_the_period_when_a_process_exits() {
    // Three processes get 30 / 3 = 10 ms slices; once C exits, A and B
    // get 30 / 2 = 15 ms. A (25 ms) therefore finishes at t=42.
    let mut sim = cfs_sim(CfsConfig {
        target_latency_ms: 30,
        min_granularity_ms: 2,
    });
    let a = sim.spawn("A", 0, 25).unwrap();
    sim.spawn("B", 0, 25).unwrap();
    sim.spawn("C", 0, 7).unwrap();
    sim.run_until_idle(10_000).unwrap();
    assert_eq!(sim.manager().stats(a).unwrap().finished_ms, Some(42));
}

#[test]
fn a_process_arriving_late_does_not_monopolize_the_cpu() {
    // Without the min_vruntime clamp, B (vruntime 0) would look 100 ms
    // behind A and run alone until it caught up.
    let mut sim = cfs_sim(CfsConfig::default());
    let a = sim.spawn("A", 0, 1_000_000).unwrap();
    for _ in 0..100 {
        sim.step().unwrap();
    }
    let a_before = cpu(&sim, a);
    let b = sim.spawn("B", 0, 1_000_000).unwrap();
    for _ in 0..40 {
        sim.step().unwrap();
    }
    let a_gained = cpu(&sim, a) - a_before;
    let b_gained = cpu(&sim, b);
    assert!(a_gained >= 15, "A only got {a_gained} ms after B arrived");
    assert!(b_gained >= 15, "B only got {b_gained} ms");
}

#[test]
fn a_resumed_process_does_not_monopolize_the_cpu() {
    let mut sim = cfs_sim(CfsConfig::default());
    let a = sim.spawn("A", 0, 1_000_000).unwrap();
    let b = sim.spawn("B", 0, 1_000_000).unwrap();
    for _ in 0..4 {
        sim.step().unwrap();
    }
    sim.manager_mut().suspend(b).unwrap();
    for _ in 0..200 {
        sim.step().unwrap();
    }
    let now = sim.now_ms();
    sim.manager_mut().resume(b, now).unwrap();
    let a_before = cpu(&sim, a);
    for _ in 0..40 {
        sim.step().unwrap();
    }
    assert!(cpu(&sim, a) - a_before >= 15);
    assert!(sim.manager().check_invariants().is_ok());
}

#[test]
fn invariants_hold_through_mixed_nice_suspend_resume_and_exit() {
    let mut sim = cfs_sim(CfsConfig::default());
    let p: Vec<ProcId> = [(-5, 40), (0, 25), (3, 30), (5, 15)]
        .iter()
        .enumerate()
        .map(|(i, &(nice, burst))| sim.spawn(format!("p{i}"), nice, burst).unwrap())
        .collect();
    let mut last_vruntime = vec![0u64; p.len()];
    for step in 0..400 {
        if step == 10 {
            sim.manager_mut().suspend(p[1]).unwrap();
        }
        if step == 60 {
            let now = sim.now_ms();
            sim.manager_mut().resume(p[1], now).unwrap();
        }
        if sim.manager().is_idle() {
            break;
        }
        sim.step().unwrap();
        assert!(sim.manager().check_invariants().is_ok(), "step {step}");
        for (i, id) in p.iter().enumerate() {
            let v = sim.manager().record(*id).unwrap().vruntime;
            assert!(v >= last_vruntime[i], "vruntime of p{i} went backwards");
            last_vruntime[i] = v;
        }
    }
    assert!(sim.manager().is_idle());
}

#[test]
fn short_interactive_style_job_still_finishes_while_a_hog_runs() {
    let mut sim = cfs_sim(CfsConfig::default());
    sim.spawn("hog", 0, 1_000_000).unwrap();
    for _ in 0..50 {
        sim.step().unwrap();
    }
    let short = sim.spawn("short", 0, 4).unwrap();
    let mut done_at = None;
    for _ in 0..100 {
        if let TickOutcome::Exited(id) = sim.step().unwrap() {
            if id == short {
                done_at = Some(sim.now_ms());
                break;
            }
        }
    }
    // It must finish within a couple of periods, not wait for the hog.
    let done_at = done_at.expect("short job never finished");
    assert!(done_at <= 50 + 2 * 20 + 4, "finished at {done_at}");
}
