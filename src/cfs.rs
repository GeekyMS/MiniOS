use std::collections::BTreeMap;

use crate::indexed_heap::IndexedHeap;
use crate::process::{ProcId, ProcessRecord, VRUNTIME_PER_MS};
use crate::ready_queue::QueueError;
use crate::scheduler::Scheduler;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CfsConfig {
    /// The window in which every runnable process should get a turn.
    pub target_latency_ms: u64,
    /// No slice is shorter than this, so many processes can't cause
    /// constant context switching.
    pub min_granularity_ms: u64,
}

impl Default for CfsConfig {
    fn default() -> Self {
        Self {
            target_latency_ms: 20,
            min_granularity_ms: 2,
        }
    }
}

/// The process that currently holds the CPU, as the scheduler sees it.
struct Current {
    id: ProcId,
    weight: u32,
    /// CPU used since it was dispatched.
    ran_ms: u64,
}

/// Completely Fair Scheduler: always runs the ready process with the
/// smallest `vruntime`, and gives each one a slice proportional to its
/// weight.
pub struct CfsScheduler {
    cfg: CfsConfig,
    /// Ready processes keyed by `vruntime`.
    heap: IndexedHeap,
    /// Weight of each queued process.
    weights: BTreeMap<ProcId, u32>,
    queued_weight: u64,
    current: Option<Current>,
    /// A floor that only moves forward: the smallest vruntime among the
    /// running process and the queue head.
    min_vruntime: u64,
}

impl CfsScheduler {
    pub fn new(cfg: CfsConfig) -> Self {
        assert!(
            cfg.min_granularity_ms > 0 && cfg.target_latency_ms >= cfg.min_granularity_ms,
            "need 0 < min_granularity <= target_latency"
        );
        Self {
            cfg,
            heap: IndexedHeap::new(),
            weights: BTreeMap::new(),
            queued_weight: 0,
            current: None,
            min_vruntime: 0,
        }
    }

    pub fn min_vruntime(&self) -> u64 {
        self.min_vruntime
    }

    /// The time slice a process of `weight` gets, given what is runnable
    /// (the queue plus the running process).
    fn ideal_slice_ms(&self, weight: u32) -> u64 {
        let runnable = self.heap.len() as u64 + 1;
        let total_weight = self.queued_weight + u64::from(weight);
        let period = self
            .cfg
            .target_latency_ms
            .max(runnable * self.cfg.min_granularity_ms);
        (period * u64::from(weight) / total_weight).max(self.cfg.min_granularity_ms)
    }

    // WHY: min_vruntime only ever moves forward. If it could move back, a
    // process joining after the running one had been alone for a while
    // could be placed behind it again and starve it.
    fn advance_min_vruntime(&mut self, running_vruntime: Option<u64>) {
        let head = self.heap.peek_min().map(|(_, key)| key);
        let candidate = match (running_vruntime, head) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if let Some(v) = candidate {
            self.min_vruntime = self.min_vruntime.max(v);
        }
    }
}

impl Default for CfsScheduler {
    fn default() -> Self {
        Self::new(CfsConfig::default())
    }
}

impl Scheduler for CfsScheduler {
    fn name(&self) -> &'static str {
        "cfs"
    }

    // WHY: clamping to min_vruntime applies to every way of becoming Ready.
    // A new process (vruntime 0) or one resumed after a long stop would
    // otherwise be far behind everyone and run alone until it caught up.
    // Clamping only ever raises vruntime, so it never goes backwards.
    fn enqueue(&mut self, record: &mut ProcessRecord, _now_ms: u64) -> Result<(), QueueError> {
        if self.heap.contains(record.id) {
            return Err(QueueError::AlreadyQueued);
        }
        if self.current.as_ref().is_some_and(|c| c.id == record.id) {
            self.current = None;
        }
        record.vruntime = record.vruntime.max(self.min_vruntime);
        self.heap.push(record.id, record.vruntime)?;
        self.weights.insert(record.id, record.weight);
        self.queued_weight += u64::from(record.weight);
        Ok(())
    }

    fn dequeue(&mut self, id: ProcId) -> bool {
        if self.current.as_ref().is_some_and(|c| c.id == id) {
            self.current = None;
        }
        if !self.heap.remove(id) {
            return false;
        }
        let weight = self.weights.remove(&id).unwrap_or(0);
        self.queued_weight -= u64::from(weight);
        true
    }

    fn pick_next(&mut self) -> Option<ProcId> {
        let (id, vruntime) = self.heap.pop_min()?;
        let weight = self.weights.remove(&id).unwrap_or(0);
        self.queued_weight -= u64::from(weight);
        self.current = Some(Current {
            id,
            weight,
            ran_ms: 0,
        });
        self.advance_min_vruntime(Some(vruntime));
        Some(id)
    }

    fn on_tick(&mut self, running: &ProcessRecord, ran_ms: u64) -> bool {
        self.advance_min_vruntime(Some(running.vruntime));
        let Some(cur) = self.current.as_mut() else {
            return false;
        };
        cur.ran_ms += ran_ms;
        let (ran, weight) = (cur.ran_ms, cur.weight);

        let Some((_, leftmost)) = self.heap.peek_min() else {
            return false; // nobody else to run
        };
        let slice = self.ideal_slice_ms(weight);
        if ran >= slice {
            return true;
        }
        if ran < self.cfg.min_granularity_ms {
            return false;
        }
        // Ran at least the minimum, and has pulled more than a slice ahead
        // of the process that has waited longest: let that one run.
        running.vruntime.saturating_sub(leftmost) > slice * VRUNTIME_PER_MS
    }

    fn queued(&self) -> Vec<ProcId> {
        self.heap.sorted().into_iter().map(|(id, _)| id).collect()
    }

    fn check_invariants(&self) -> Result<(), String> {
        self.heap.check()?;
        if self.weights.len() != self.heap.len() {
            return Err("cfs: weights and heap hold different counts".to_string());
        }
        let sum: u64 = self.weights.values().map(|&w| u64::from(w)).sum();
        if sum != self.queued_weight {
            return Err(format!(
                "cfs: queued_weight {} != sum of weights {sum}",
                self.queued_weight
            ));
        }
        if let Some(c) = &self.current {
            if self.heap.contains(c.id) {
                return Err(format!("cfs: running id {} is also queued", c.id));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::{Manager, TickOutcome};
    use crate::process::{Backend, NICE_0_WEIGHT, nice_to_weight};
    use crate::scheduler::RoundRobinScheduler;
    use crate::sim::Sim;

    fn record(n: u32, nice: i8, vruntime: u64) -> ProcessRecord {
        let mut r = ProcessRecord::new(
            ProcId::new(n),
            format!("p{n}"),
            nice,
            nice_to_weight(nice).unwrap(),
            Backend::Simulated {
                burst_ms: 100,
                remaining_ms: 100,
            },
        );
        r.vruntime = vruntime;
        r
    }

    fn cfs_sim(cfg: CfsConfig) -> Sim {
        Sim::new(Manager::with_scheduler(Box::new(CfsScheduler::new(cfg))), 1)
    }

    fn cpu(sim: &Sim, id: ProcId) -> u64 {
        sim.manager().stats(id).unwrap().cpu_ms
    }

    #[test]
    fn queue_is_ordered_by_vruntime_and_ties_keep_arrival_order() {
        let mut s = CfsScheduler::default();
        s.enqueue(&mut record(1, 0, 300), 0).unwrap();
        s.enqueue(&mut record(2, 0, 100), 0).unwrap();
        s.enqueue(&mut record(3, 0, 100), 0).unwrap();
        s.enqueue(&mut record(4, 0, 200), 0).unwrap();
        let ids: Vec<u32> = s.queued().iter().map(|i| i.get()).collect();
        assert_eq!(ids, vec![2, 3, 4, 1]);
        assert!(s.check_invariants().is_ok());
    }

    #[test]
    fn enqueue_clamps_a_low_vruntime_up_to_min_vruntime() {
        let mut s = CfsScheduler::default();
        s.min_vruntime = 5_000;
        let mut stale = record(1, 0, 100); // e.g. resumed after a long stop
        s.enqueue(&mut stale, 0).unwrap();
        assert_eq!(stale.vruntime, 5_000);
    }

    #[test]
    fn enqueue_never_lowers_a_higher_vruntime() {
        let mut s = CfsScheduler::default();
        s.min_vruntime = 5_000;
        let mut ahead = record(1, 0, 9_000);
        s.enqueue(&mut ahead, 0).unwrap();
        assert_eq!(ahead.vruntime, 9_000);
    }

    #[test]
    fn min_vruntime_never_moves_backwards() {
        let mut s = CfsScheduler::default();
        s.enqueue(&mut record(1, 0, 4_000), 0).unwrap();
        s.pick_next();
        assert_eq!(s.min_vruntime(), 4_000);
        s.enqueue(&mut record(2, 0, 0), 0).unwrap(); // clamped up to 4_000
        s.advance_min_vruntime(Some(1_000));
        assert_eq!(s.min_vruntime(), 4_000);
    }

    #[test]
    fn slice_is_proportional_to_weight_and_floored_at_min_granularity() {
        let mut s = CfsScheduler::new(CfsConfig {
            target_latency_ms: 20,
            min_granularity_ms: 2,
        });
        // Two equal processes (one queued, one running): half the period each.
        s.enqueue(&mut record(1, 0, 0), 0).unwrap();
        assert_eq!(s.ideal_slice_ms(NICE_0_WEIGHT), 10);

        // Many processes: the period stretches to n * min_granularity, so
        // each equal process still gets the minimum, never less.
        for n in 2..=40 {
            s.enqueue(&mut record(n, 0, 0), 0).unwrap();
        }
        assert_eq!(s.ideal_slice_ms(NICE_0_WEIGHT), 2);
    }

    #[test]
    fn heavier_process_gets_a_longer_slice() {
        let mut s = CfsScheduler::default();
        s.enqueue(&mut record(1, 0, 0), 0).unwrap();
        let heavy = s.ideal_slice_ms(nice_to_weight(-5).unwrap());
        let light = s.ideal_slice_ms(nice_to_weight(5).unwrap());
        assert!(heavy > light);
    }

    #[test]
    fn dequeue_updates_the_weight_total() {
        let mut s = CfsScheduler::default();
        s.enqueue(&mut record(1, 0, 0), 0).unwrap();
        s.enqueue(&mut record(2, -5, 0), 0).unwrap();
        assert!(s.dequeue(ProcId::new(2)));
        assert!(!s.dequeue(ProcId::new(2)));
        assert_eq!(s.queued_weight, u64::from(NICE_0_WEIGHT));
        assert!(s.check_invariants().is_ok());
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
            Manager::with_scheduler(Box::new(RoundRobinScheduler::new(10))),
            1,
        ));
        let key = |m: &crate::stats::Metrics| -> Vec<(u64, u64, u64)> {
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
}
