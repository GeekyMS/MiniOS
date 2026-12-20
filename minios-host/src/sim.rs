use minios_core::manager::{Manager, ManagerError, TickOutcome};
use minios_core::process::{Backend, ProcId};
use minios_core::stats::Metrics;

/// The outer parent process: it owns the clock and drives the `Manager`
/// one tick at a time. The core never reads time itself; this is the only
/// place that decides what "now" is. In a kernel, the timer interrupt
/// would take this role.
pub struct Sim {
    manager: Manager,
    now_ms: u64,
    tick_ms: u64,
}

impl Sim {
    pub fn new(manager: Manager, tick_ms: u64) -> Self {
        assert!(tick_ms > 0, "tick must be at least 1 ms");
        Self {
            manager,
            now_ms: 0,
            tick_ms,
        }
    }

    pub fn now_ms(&self) -> u64 {
        self.now_ms
    }

    pub fn manager(&self) -> &Manager {
        &self.manager
    }

    pub fn manager_mut(&mut self) -> &mut Manager {
        &mut self.manager
    }

    /// Create a simulated process with the given CPU burst, arriving now.
    pub fn spawn(
        &mut self,
        name: impl Into<String>,
        nice: i8,
        burst_ms: u64,
    ) -> Result<ProcId, ManagerError> {
        let backend = Backend::Simulated {
            burst_ms,
            remaining_ms: burst_ms,
        };
        self.manager.add(name, nice, backend, self.now_ms)
    }

    /// Advance one tick: dispatch if the CPU is free, then let the running
    /// process (if any) use the tick.
    pub fn step(&mut self) -> Result<TickOutcome, ManagerError> {
        if self.manager.running().is_none() {
            self.manager.dispatch_next(self.now_ms);
        }
        self.now_ms += self.tick_ms;
        self.manager.tick(self.now_ms, self.tick_ms)
    }

    /// Step until nothing is running or ready, or until `max_ms` of
    /// simulated time has passed. Returns each non-idle outcome in order.
    pub fn run_until_idle(&mut self, max_ms: u64) -> Result<Vec<TickOutcome>, ManagerError> {
        let mut log = Vec::new();
        while !self.manager.is_idle() && self.now_ms < max_ms {
            log.push(self.step()?);
        }
        Ok(log)
    }

    pub fn metrics(&self) -> Metrics {
        self.manager.metrics()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fifo_sim() -> Sim {
        Sim::new(Manager::new(), 1)
    }

    #[test]
    fn fifo_runs_jobs_to_completion_in_arrival_order() {
        let mut sim = fifo_sim();
        let a = sim.spawn("A", 0, 30).unwrap();
        let b = sim.spawn("B", 0, 10).unwrap();
        let c = sim.spawn("C", 0, 20).unwrap();

        let log = sim.run_until_idle(1_000).unwrap();

        let exits: Vec<ProcId> = log
            .iter()
            .filter_map(|o| match o {
                TickOutcome::Exited(id) => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(exits, vec![a, b, c]);
        assert_eq!(sim.now_ms(), 60);
        assert!(sim.manager().check_invariants().is_ok());
    }

    #[test]
    fn fifo_metrics_match_hand_computed_values() {
        let mut sim = fifo_sim();
        sim.spawn("A", 0, 30).unwrap();
        sim.spawn("B", 0, 10).unwrap();
        sim.spawn("C", 0, 20).unwrap();
        sim.run_until_idle(1_000).unwrap();

        let m = sim.metrics();
        let waits: Vec<u64> = m.procs.iter().map(|p| p.wait_ms).collect();
        let turnarounds: Vec<u64> = m.procs.iter().map(|p| p.turnaround_ms).collect();
        assert_eq!(waits, vec![0, 30, 40]);
        assert_eq!(turnarounds, vec![30, 40, 60]);
        assert_eq!(m.avg_wait_ms, 23); // 70 / 3, rounded down
        assert_eq!(m.avg_turnaround_ms, 43); // 130 / 3, rounded down
    }

    #[test]
    fn invariants_hold_after_every_tick() {
        let mut sim = fifo_sim();
        sim.spawn("A", 0, 7).unwrap();
        sim.spawn("B", 2, 5).unwrap();
        while !sim.manager().is_idle() {
            sim.step().unwrap();
            assert!(sim.manager().check_invariants().is_ok());
        }
    }

    #[test]
    fn vruntime_never_decreases_across_ticks() {
        let mut sim = fifo_sim();
        let a = sim.spawn("A", -3, 20).unwrap();
        let mut last = 0;
        while !sim.manager().is_idle() {
            sim.step().unwrap();
            let v = sim.manager().record(a).unwrap().vruntime;
            assert!(v >= last);
            last = v;
        }
    }

    #[test]
    fn the_clock_advances_even_when_nothing_is_ready() {
        let mut sim = fifo_sim();
        assert_eq!(sim.step(), Ok(TickOutcome::Idle));
        assert_eq!(sim.now_ms(), 1);
    }

    #[test]
    fn a_process_spawned_mid_run_waits_for_the_one_already_running() {
        let mut sim = fifo_sim();
        let a = sim.spawn("A", 0, 10).unwrap();
        for _ in 0..4 {
            sim.step().unwrap();
        }
        let b = sim.spawn("B", 0, 3).unwrap(); // arrives at t=4
        sim.run_until_idle(1_000).unwrap();

        let sa = sim.manager().stats(a).unwrap();
        let sb = sim.manager().stats(b).unwrap();
        assert_eq!(sa.finished_ms, Some(10));
        assert_eq!(sb.created_ms, 4);
        assert_eq!(sb.response_ms(), Some(6));
        assert_eq!(sb.finished_ms, Some(13));
    }
}
