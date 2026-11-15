use std::collections::{BTreeMap, HashSet};

use crate::process::{
    Backend, ExitInfo, NICE_0_WEIGHT, ProcId, ProcState, ProcessRecord, TransitionError,
};
use crate::process_table::{ProcessTable, TableError};
use crate::ready_queue::QueueError;
use crate::scheduler::{FifoScheduler, Scheduler};
use crate::stats::{Metrics, ProcMetrics, Stats};

#[derive(Debug, PartialEq, Eq)]
pub enum ManagerError {
    UnknownId,
    Transition(TransitionError),
    Table(TableError),
    Queue(QueueError),
}

impl From<TableError> for ManagerError {
    fn from(e: TableError) -> Self {
        ManagerError::Table(e)
    }
}

impl From<TransitionError> for ManagerError {
    fn from(e: TransitionError) -> Self {
        ManagerError::Transition(e)
    }
}

impl From<QueueError> for ManagerError {
    fn from(e: QueueError) -> Self {
        ManagerError::Queue(e)
    }
}

#[derive(Debug, Clone)]
pub struct ProcSummary {
    pub id: ProcId,
    pub name: String,
    pub state: ProcState,
}

/// What happened during one `Manager::tick`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickOutcome {
    /// Nothing was running.
    Idle,
    /// The running process used the tick and keeps the CPU.
    Ran(ProcId),
    /// The scheduler took the CPU away; the process is Ready again.
    Preempted(ProcId),
    /// The process used up its burst and exited.
    Exited(ProcId),
}

/// Owns the process table, the scheduler (which owns the ready queue), and
/// the `running` slot together, and is the only component that may move a
/// process between "queued", "running", and "gone". Keeping all of it
/// behind one API (and, from M5 on, one lock) is what lets
/// `check_invariants` reason about everything at once.
pub struct Manager {
    table: ProcessTable,
    sched: Box<dyn Scheduler>,
    stats: BTreeMap<ProcId, Stats>,
    running: Option<ProcId>,
}

impl Manager {
    /// A manager using FIFO scheduling.
    pub fn new() -> Self {
        Self::with_scheduler(Box::new(FifoScheduler::new()))
    }

    pub fn with_scheduler(sched: Box<dyn Scheduler>) -> Self {
        Self {
            table: ProcessTable::new(),
            sched,
            stats: BTreeMap::new(),
            running: None,
        }
    }

    pub fn scheduler_name(&self) -> &'static str {
        self.sched.name()
    }

    pub fn add(
        &mut self,
        name: impl Into<String>,
        nice: i8,
        backend: Backend,
        now_ms: u64,
    ) -> Result<ProcId, ManagerError> {
        let id = self.table.insert(name, nice, backend)?;
        self.stats.insert(id, Stats::new(now_ms));
        // WHY: table insert happens before the queue push, and never the
        // other order — see `remove` below for why that sequencing keeps
        // I1 ("every queued id exists in the table") from ever being
        // briefly false.
        let record = self.table.get(id).expect("just inserted");
        self.sched
            .enqueue(record, now_ms)
            .expect("a freshly assigned id cannot already be queued");
        Ok(id)
    }

    /// Give the CPU to the scheduler's next pick. Does nothing if a process
    /// is already running (at most one at a time, I3) or nothing is ready.
    pub fn dispatch_next(&mut self, now_ms: u64) -> Option<ProcId> {
        if self.running.is_some() {
            return None;
        }
        let id = self.sched.pick_next()?;
        let record = self.table.get_mut(id)?;
        record.transition(ProcState::Running).ok()?;
        self.stats.get_mut(&id)?.first_run_ms.get_or_insert(now_ms);
        self.running = Some(id);
        Some(id)
    }

    pub fn preempt(&mut self, now_ms: u64) -> Option<ProcId> {
        let id = self.running.take()?;
        let record = self.table.get_mut(id)?;
        record.transition(ProcState::Ready).ok()?;
        self.sched.enqueue(record, now_ms).ok();
        Some(id)
    }

    /// Charge the running process for one tick and apply the outcome.
    ///
    /// `now_ms` is the time at the *end* of the interval and `dt_ms` its
    /// length. The process only uses what it has left of its burst, so an
    /// exit is stamped at the moment the burst actually finished, not at
    /// the end of the tick.
    // WHY: tick is a Manager method, not a Scheduler one, because charging
    // touches the record, the stats and the running slot together. The
    // scheduler only gets to vote on preemption afterwards (`on_tick`).
    pub fn tick(&mut self, now_ms: u64, dt_ms: u64) -> Result<TickOutcome, ManagerError> {
        let Some(id) = self.running else {
            return Ok(TickOutcome::Idle);
        };
        let record = self.table.get_mut(id).ok_or(ManagerError::UnknownId)?;
        let (ran, finished) = match &mut record.backend {
            Backend::Simulated { remaining_ms, .. } => {
                let ran = dt_ms.min(*remaining_ms);
                *remaining_ms -= ran;
                (ran, *remaining_ms == 0)
            }
        };
        // vruntime advances inversely to weight: heavier (lower nice)
        // processes age more slowly and so get more CPU under CFS.
        record.vruntime += ran * u64::from(NICE_0_WEIGHT) / u64::from(record.weight);
        self.stats
            .get_mut(&id)
            .ok_or(ManagerError::UnknownId)?
            .cpu_ms += ran;

        if finished {
            let at_ms = now_ms.saturating_sub(dt_ms - ran);
            self.mark_exited(
                id,
                ExitInfo {
                    code: Some(0),
                    signal: None,
                    at_ms,
                },
            )?;
            return Ok(TickOutcome::Exited(id));
        }
        if self.sched.on_tick(record, ran) {
            self.preempt(now_ms);
            return Ok(TickOutcome::Preempted(id));
        }
        Ok(TickOutcome::Ran(id))
    }

    pub fn mark_exited(&mut self, id: ProcId, info: ExitInfo) -> Result<(), ManagerError> {
        let record = self.table.get_mut(id).ok_or(ManagerError::UnknownId)?;
        record.transition(ProcState::Exited(info))?;
        if self.running == Some(id) {
            self.running = None;
        }
        self.sched.dequeue(id);
        if let Some(stats) = self.stats.get_mut(&id) {
            stats.finished_ms = Some(info.at_ms);
        }
        Ok(())
    }

    pub fn suspend(&mut self, id: ProcId) -> Result<(), ManagerError> {
        let record = self.table.get_mut(id).ok_or(ManagerError::UnknownId)?;
        record.transition(ProcState::Stopped)?;
        if self.running == Some(id) {
            self.running = None;
        }
        self.sched.dequeue(id);
        Ok(())
    }

    pub fn resume(&mut self, id: ProcId, now_ms: u64) -> Result<(), ManagerError> {
        let record = self.table.get_mut(id).ok_or(ManagerError::UnknownId)?;
        record.transition(ProcState::Ready)?;
        self.sched.enqueue(record, now_ms)?;
        Ok(())
    }

    pub fn remove(&mut self, id: ProcId) -> Option<ProcessRecord> {
        // WHY: dequeue first, then remove from the table. If this were
        // reversed, a reader in between the two steps could observe a
        // queue entry pointing at an id the table no longer has -- I1
        // would be violated, even if only for an instant.
        self.sched.dequeue(id);
        if self.running == Some(id) {
            self.running = None;
        }
        self.stats.remove(&id);
        self.table.remove(id)
    }

    pub fn snapshot(&self) -> Vec<ProcSummary> {
        self.table
            .list()
            .map(|r| ProcSummary {
                id: r.id,
                name: r.name.clone(),
                state: r.state,
            })
            .collect()
    }

    pub fn queue_order(&self) -> Vec<ProcId> {
        self.sched.queued()
    }

    pub fn running(&self) -> Option<ProcId> {
        self.running
    }

    /// True when nothing is running and nothing is ready.
    pub fn is_idle(&self) -> bool {
        self.running.is_none() && self.sched.queued().is_empty()
    }

    pub fn stats(&self, id: ProcId) -> Option<&Stats> {
        self.stats.get(&id)
    }

    pub fn record(&self, id: ProcId) -> Option<&ProcessRecord> {
        self.table.get(id)
    }

    /// Metrics for every process that has exited, in id order.
    pub fn metrics(&self) -> Metrics {
        let procs = self
            .table
            .list()
            .filter_map(|r| {
                let s = self.stats.get(&r.id)?;
                Some(ProcMetrics {
                    id: r.id,
                    name: r.name.clone(),
                    cpu_ms: s.cpu_ms,
                    wait_ms: s.wait_ms()?,
                    turnaround_ms: s.turnaround_ms()?,
                    response_ms: s.response_ms()?,
                })
            })
            .collect();
        Metrics::from_procs(procs)
    }

    /// Checks invariants I1-I6. Real assertions, not just documentation:
    /// every manager test calls this after every operation.
    pub fn check_invariants(&self) -> Result<(), String> {
        // I1 + I2: every queued id exists, is Ready, and appears once.
        let queued = self.sched.queued();
        let mut seen = HashSet::new();
        for &id in &queued {
            if !seen.insert(id) {
                return Err(format!("I2 violated: {id} queued twice"));
            }
            match self.table.get(id) {
                None => return Err(format!("I1 violated: queued id {id} not in table")),
                Some(r) if r.state != ProcState::Ready => {
                    return Err(format!(
                        "I1 violated: queued id {id} is {:?}, not Ready",
                        r.state
                    ));
                }
                _ => {}
            }
        }

        // I3: at most one Running record, and it matches self.running.
        let running_in_table: Vec<ProcId> = self
            .table
            .list()
            .filter(|r| r.state == ProcState::Running)
            .map(|r| r.id)
            .collect();
        match (running_in_table.as_slice(), self.running) {
            ([], None) => {}
            ([id], Some(running)) if *id == running => {}
            _ => {
                return Err(format!(
                    "I3 violated: table running = {running_in_table:?}, manager.running = {:?}",
                    self.running
                ));
            }
        }

        // I4: an Exited record is never queued and never running.
        for r in self.table.list() {
            if matches!(r.state, ProcState::Exited(_)) {
                if seen.contains(&r.id) {
                    return Err(format!("I4 violated: exited id {} still queued", r.id));
                }
                if self.running == Some(r.id) {
                    return Err(format!("I4 violated: exited id {} still running", r.id));
                }
            }
        }

        // I5: stats and the table describe the same set of processes.
        if self.stats.len() != self.table.list().count()
            || self.table.list().any(|r| !self.stats.contains_key(&r.id))
        {
            return Err("I5 violated: stats and table hold different ids".to_string());
        }

        // I6: CPU charged plus CPU remaining always equals the burst.
        for r in self.table.list() {
            let Backend::Simulated {
                burst_ms,
                remaining_ms,
            } = r.backend;
            let cpu = self.stats[&r.id].cpu_ms;
            if cpu + remaining_ms != burst_ms {
                return Err(format!(
                    "I6 violated: id {} cpu {cpu} + remaining {remaining_ms} != burst {burst_ms}",
                    r.id
                ));
            }
        }

        Ok(())
    }
}

impl Default for Manager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backend() -> Backend {
        Backend::Simulated {
            burst_ms: 100,
            remaining_ms: 100,
        }
    }

    #[test]
    fn removing_a_queued_process_also_dequeues_it() {
        let mut m = Manager::new();
        let a = m.add("a", 0, backend(), 0).unwrap();
        let b = m.add("b", 0, backend(), 0).unwrap();

        m.remove(a);

        assert_eq!(m.queue_order(), vec![b]);
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn exited_process_cannot_be_resumed_or_requeued() {
        let mut m = Manager::new();
        let a = m.add("a", 0, backend(), 0).unwrap();

        m.mark_exited(
            a,
            ExitInfo {
                code: Some(0),
                signal: None,
                at_ms: 10,
            },
        )
        .unwrap();

        assert!(m.resume(a, 20).is_err());
        assert!(!m.queue_order().contains(&a));
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn dispatch_marks_exactly_one_process_running() {
        let mut m = Manager::new();
        let a = m.add("a", 0, backend(), 0).unwrap();
        let _b = m.add("b", 0, backend(), 0).unwrap();

        let dispatched = m.dispatch_next(0);

        assert_eq!(dispatched, Some(a));
        assert_eq!(m.running(), Some(a));
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn preempt_returns_running_job_to_ready_and_clears_running_slot() {
        let mut m = Manager::new();
        let a = m.add("a", 0, backend(), 0).unwrap();
        m.dispatch_next(0);

        m.preempt(10);

        assert_eq!(m.running(), None);
        assert_eq!(m.queue_order(), vec![a]);
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn dispatch_after_preempt_can_pick_a_different_job() {
        let mut m = Manager::new();
        let a = m.add("a", 0, backend(), 0).unwrap();
        let b = m.add("b", 0, backend(), 0).unwrap();

        m.dispatch_next(0); // a runs
        m.preempt(10); // a -> back of queue, running slot cleared
        let next = m.dispatch_next(10);

        assert_eq!(next, Some(b));
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn suspend_and_resume_round_trip() {
        let mut m = Manager::new();
        let a = m.add("a", 0, backend(), 0).unwrap();
        m.dispatch_next(0);

        m.suspend(a).unwrap();
        assert!(!m.queue_order().contains(&a));
        assert!(m.check_invariants().is_ok());

        m.resume(a, 10).unwrap();
        assert_eq!(m.queue_order(), vec![a]);
        assert!(m.check_invariants().is_ok());
    }

    // --- scheduler hooks, tick, stats ---

    /// A deliberately different policy (last in, first out) used to show
    /// that `Manager` depends only on the `Scheduler` trait.
    struct LifoScheduler(Vec<ProcId>);

    impl Scheduler for LifoScheduler {
        fn name(&self) -> &'static str {
            "lifo"
        }
        fn enqueue(&mut self, record: &ProcessRecord, _now_ms: u64) -> Result<(), QueueError> {
            if self.0.contains(&record.id) {
                return Err(QueueError::AlreadyQueued);
            }
            self.0.push(record.id);
            Ok(())
        }
        fn dequeue(&mut self, id: ProcId) -> bool {
            let before = self.0.len();
            self.0.retain(|&x| x != id);
            self.0.len() != before
        }
        fn pick_next(&mut self) -> Option<ProcId> {
            self.0.pop()
        }
        fn on_tick(&mut self, _running: &ProcessRecord, _ran_ms: u64) -> bool {
            false
        }
        fn queued(&self) -> Vec<ProcId> {
            self.0.iter().rev().copied().collect()
        }
    }

    fn burst(ms: u64) -> Backend {
        Backend::Simulated {
            burst_ms: ms,
            remaining_ms: ms,
        }
    }

    #[test]
    fn manager_runs_under_any_scheduler_implementation() {
        let mut m = Manager::with_scheduler(Box::new(LifoScheduler(Vec::new())));
        let _a = m.add("a", 0, backend(), 0).unwrap();
        let b = m.add("b", 0, backend(), 0).unwrap();
        assert_eq!(m.scheduler_name(), "lifo");

        assert_eq!(m.dispatch_next(0), Some(b)); // LIFO picks the newest
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn dispatch_does_nothing_while_something_is_already_running() {
        let mut m = Manager::new();
        let a = m.add("a", 0, backend(), 0).unwrap();
        let _b = m.add("b", 0, backend(), 0).unwrap();

        assert_eq!(m.dispatch_next(0), Some(a));
        assert_eq!(m.dispatch_next(5), None);
        assert_eq!(m.running(), Some(a));
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn out_of_range_nice_is_rejected_by_add() {
        let mut m = Manager::new();
        assert_eq!(
            m.add("x", 50, backend(), 0),
            Err(ManagerError::Table(TableError::InvalidNice))
        );
        assert!(m.snapshot().is_empty());
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn tick_on_an_idle_cpu_reports_idle() {
        let mut m = Manager::new();
        assert_eq!(m.tick(1, 1), Ok(TickOutcome::Idle));
    }

    #[test]
    fn tick_charges_cpu_and_burst_and_keeps_running() {
        let mut m = Manager::new();
        let a = m.add("a", 0, burst(10), 0).unwrap();
        m.dispatch_next(0);

        assert_eq!(m.tick(4, 4), Ok(TickOutcome::Ran(a)));

        assert_eq!(m.stats(a).unwrap().cpu_ms, 4);
        assert_eq!(m.running(), Some(a));
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn tick_exits_the_process_when_the_burst_is_used_up() {
        let mut m = Manager::new();
        let a = m.add("a", 0, burst(3), 0).unwrap();
        m.dispatch_next(0);

        assert_eq!(m.tick(2, 2), Ok(TickOutcome::Ran(a)));
        assert_eq!(m.tick(4, 2), Ok(TickOutcome::Exited(a)));

        assert_eq!(m.running(), None);
        // Needed only 1 of the 2 ms in the last tick, so it finished at t=3.
        assert_eq!(m.stats(a).unwrap().finished_ms, Some(3));
        assert_eq!(m.stats(a).unwrap().cpu_ms, 3);
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn vruntime_advances_slower_for_heavier_processes() {
        let mut m = Manager::new();
        let heavy = m.add("heavy", -5, burst(100), 0).unwrap();
        m.dispatch_next(0);
        m.tick(10, 10).unwrap();
        let heavy_v = m.record(heavy).unwrap().vruntime;
        m.suspend(heavy).unwrap();

        let light = m.add("light", 5, burst(100), 10).unwrap();
        m.dispatch_next(10);
        m.tick(20, 10).unwrap();
        let light_v = m.record(light).unwrap().vruntime;

        assert!(heavy_v < 10 && light_v > 10);
        assert!(heavy_v < light_v);
    }

    #[test]
    fn stats_record_response_wait_and_turnaround() {
        let mut m = Manager::new();
        let a = m.add("a", 0, burst(5), 0).unwrap();
        let b = m.add("b", 0, burst(5), 0).unwrap();

        let mut now = 0;
        while !m.is_idle() {
            m.dispatch_next(now);
            now += 1;
            m.tick(now, 1).unwrap();
            assert!(m.check_invariants().is_ok());
        }

        let sa = m.stats(a).unwrap();
        assert_eq!(
            (sa.response_ms(), sa.wait_ms(), sa.turnaround_ms()),
            (Some(0), Some(0), Some(5))
        );
        let sb = m.stats(b).unwrap();
        assert_eq!(
            (sb.response_ms(), sb.wait_ms(), sb.turnaround_ms()),
            (Some(5), Some(5), Some(10))
        );

        let metrics = m.metrics();
        assert_eq!(metrics.procs.len(), 2);
        assert_eq!(metrics.avg_wait_ms, 2); // (0 + 5) / 2, rounded down
    }

    #[test]
    fn metrics_skip_processes_that_have_not_finished() {
        let mut m = Manager::new();
        m.add("a", 0, burst(5), 0).unwrap();
        assert!(m.metrics().procs.is_empty());
    }

    #[test]
    fn removing_a_process_drops_its_stats() {
        let mut m = Manager::new();
        let a = m.add("a", 0, backend(), 0).unwrap();
        m.remove(a);
        assert!(m.stats(a).is_none());
        assert!(m.check_invariants().is_ok());
    }
}
