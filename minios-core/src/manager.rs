use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::executor::{ExecError, ExecHandle, Executor, SIGKILL_NUM};
use crate::process::{
    Backend, ExitInfo, NICE_0_WEIGHT, ProcId, ProcState, ProcessRecord, TransitionError,
    VRUNTIME_PER_MS,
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
    /// An external process was requested but no `Executor` is attached.
    NoExecutor,
    Exec(ExecError),
}

impl From<ExecError> for ManagerError {
    fn from(e: ExecError) -> Self {
        ManagerError::Exec(e)
    }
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

fn external_handle(backend: &Backend) -> Option<ExecHandle> {
    match backend {
        Backend::External { handle } => Some(*handle),
        Backend::Simulated { .. } => None,
    }
}

/// The attached executor, or `NoExecutor`. Takes the field (not `&mut
/// self`) so callers can keep other fields of the manager borrowed.
fn exec_of<E>(exec: &mut Option<E>) -> Result<&mut E, ManagerError> {
    exec.as_mut().ok_or(ManagerError::NoExecutor)
}

/// Owns the process table, the scheduler (which owns the ready queue), and
/// the `running` slot together, and is the only component that may move a
/// process between "queued", "running", and "gone". Keeping all of it
/// behind one API (and, from M5 on, one lock) is what lets
/// `check_invariants` reason about everything at once.
///
/// By default the scheduler and executor are chosen at run time. The kernel
/// names its own types instead, so the compiler can check that the whole
/// thing is safe to share between threads.
pub struct Manager<S = Box<dyn Scheduler>, E = Box<dyn Executor>> {
    table: ProcessTable,
    sched: S,
    stats: BTreeMap<ProcId, Stats>,
    running: Option<ProcId>,
    /// Starts, stops and reaps the real processes behind
    /// `Backend::External`. `None` for purely simulated runs.
    exec: Option<E>,
    /// The latest time any call has told us about. Used to timestamp
    /// events that arrive without a time of their own (a process that
    /// vanished while being suspended).
    last_ms: u64,
}

impl Manager {
    /// A manager using FIFO scheduling.
    pub fn new() -> Self {
        Self::with_scheduler(Box::new(FifoScheduler::new()))
    }

    pub fn with_scheduler(sched: Box<dyn Scheduler>) -> Self {
        Self::build(sched, None)
    }

    /// A manager that can also run real processes through `exec`.
    pub fn with_executor(sched: Box<dyn Scheduler>, exec: Box<dyn Executor>) -> Self {
        Self::build(sched, Some(exec))
    }
}

impl<S: Scheduler, E: Executor> Manager<S, E> {
    /// Like `with_executor`, for types known when compiling.
    pub fn with_parts(sched: S, exec: E) -> Self {
        Self::build(sched, Some(exec))
    }

    fn build(sched: S, exec: Option<E>) -> Self {
        Self {
            table: ProcessTable::new(),
            sched,
            stats: BTreeMap::new(),
            running: None,
            exec,
            last_ms: 0,
        }
    }

    /// Limit how many processes can exist at once (exited ones count until
    /// removed).
    pub fn with_max_processes(mut self, max: usize) -> Self {
        self.table.set_max(max);
        self
    }

    fn note_time(&mut self, now_ms: u64) {
        self.last_ms = self.last_ms.max(now_ms);
    }

    // WHY: if the executor says a process is gone while the manager still
    // expects it (resume/stop failed, or polling failed), keeping it around
    // would leave a ghost that can never exit. It is recorded as Exited
    // with no code and no signal, so it is visibly "lost", not "succeeded".
    fn lose(&mut self, id: ProcId) {
        let info = ExitInfo {
            code: None,
            signal: None,
            at_ms: self.last_ms,
        };
        let _ = self.mark_exited(id, info);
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
        self.note_time(now_ms);
        let id = self.table.insert(name, nice, backend)?;
        self.stats.insert(id, Stats::new(now_ms));
        // WHY: table insert happens before the queue push, and never the
        // other order — see `remove` below for why that sequencing keeps
        // I1 ("every queued id exists in the table") from ever being
        // briefly false.
        let record = self.table.get_mut(id).ok_or(ManagerError::UnknownId)?;
        if let Err(e) = self.sched.enqueue(record, now_ms) {
            // Undo the insert: a Ready process that is not queued would
            // never run (I8).
            self.stats.remove(&id);
            self.table.remove(id);
            return Err(e.into());
        }
        Ok(id)
    }

    /// Start a real process through the executor and add it. It begins
    /// stopped and Ready; the scheduler decides when it runs.
    pub fn add_external(
        &mut self,
        name: impl Into<String>,
        nice: i8,
        burst_ms: u64,
        now_ms: u64,
    ) -> Result<ProcId, ManagerError> {
        // Check before spawning, so a rejected request never starts a process.
        let name = name.into();
        self.table.check_insert(&name, nice)?;
        let handle = exec_of(&mut self.exec)?.spawn(burst_ms)?;
        let result = self.add(name, nice, Backend::External { handle }, now_ms);
        if result.is_err() {
            if let Some(exec) = self.exec.as_mut() {
                let _ = exec.kill(handle);
            }
        }
        result
    }

    /// Give the CPU to the scheduler's next pick. Does nothing if a process
    /// is already running (at most one at a time, I3) or nothing is ready.
    pub fn dispatch_next(&mut self, now_ms: u64) -> Option<ProcId> {
        if self.running.is_some() {
            return None;
        }
        self.note_time(now_ms);
        let id = self.sched.pick_next()?;
        // WHY: the id is already out of the queue. From here on it must end
        // up Running or Exited, never Ready-but-unqueued (invisible forever,
        // I8), so a failed transition records it as lost instead of
        // quietly returning.
        let record = self.table.get_mut(id)?;
        if record.transition(ProcState::Running).is_err() {
            self.lose(id);
            return None;
        }
        let handle = external_handle(&record.backend);
        if let Some(stats) = self.stats.get_mut(&id) {
            stats.first_run_ms.get_or_insert(now_ms);
        }
        self.running = Some(id);
        if let Some(h) = handle {
            let resumed = exec_of(&mut self.exec).and_then(|e| Ok(e.resume(h)?));
            if resumed.is_err() {
                self.lose(id);
                return None;
            }
        }
        Some(id)
    }

    pub fn preempt(&mut self, now_ms: u64) -> Option<ProcId> {
        self.note_time(now_ms);
        let id = self.running.take()?;
        let record = self.table.get_mut(id)?;
        record.transition(ProcState::Ready).ok()?;
        let handle = external_handle(&record.backend);
        if let Some(h) = handle {
            // Stop it on the OS side before it can be picked again.
            let stopped = exec_of(&mut self.exec).and_then(|e| Ok(e.stop(h)?));
            if stopped.is_err() {
                self.lose(id);
                return Some(id);
            }
        }
        let record = self.table.get_mut(id)?;
        // A process that cannot be re-queued would be Ready but never run
        // again (I8), so it is recorded as lost rather than ignored.
        if self.sched.enqueue(record, now_ms).is_err() {
            self.lose(id);
        }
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
        self.note_time(now_ms);
        let Some(id) = self.running else {
            return Ok(TickOutcome::Idle);
        };
        let record = self.table.get_mut(id).ok_or(ManagerError::UnknownId)?;
        let handle = external_handle(&record.backend);
        let (ran, finished) = match &mut record.backend {
            Backend::Simulated { remaining_ms, .. } => {
                let ran = dt_ms.min(*remaining_ms);
                *remaining_ms -= ran;
                (ran, *remaining_ms == 0)
            }
            // A real process is charged the whole interval (it was Running
            // for all of it); whether it finished is asked of the executor.
            Backend::External { .. } => (dt_ms, false),
        };
        // vruntime advances inversely to weight: heavier (lower nice)
        // processes age more slowly and so get more CPU under CFS.
        // Saturating: a huge `dt_ms` must not crash the kernel.
        let aged = ran.saturating_mul(VRUNTIME_PER_MS * u64::from(NICE_0_WEIGHT))
            / u64::from(record.weight.max(1));
        record.vruntime = record.vruntime.saturating_add(aged);
        let stats = self.stats.get_mut(&id).ok_or(ManagerError::UnknownId)?;
        stats.cpu_ms = stats.cpu_ms.saturating_add(ran);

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
        if let Some(h) = handle {
            let polled = exec_of(&mut self.exec).and_then(|e| Ok(e.poll_exit(h)?));
            match polled {
                Ok(None) => {}
                Ok(Some(exit)) => {
                    let info = ExitInfo {
                        code: exit.code,
                        signal: exit.signal,
                        at_ms: now_ms,
                    };
                    self.mark_exited(id, info)?;
                    return Ok(TickOutcome::Exited(id));
                }
                Err(_) => {
                    self.lose(id);
                    return Ok(TickOutcome::Exited(id));
                }
            }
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
        let handle = external_handle(&record.backend);
        if self.running == Some(id) {
            self.running = None;
        }
        self.sched.dequeue(id);
        if let Some(stats) = self.stats.get_mut(&id) {
            stats.finished_ms = Some(info.at_ms);
        }
        // Safety net: make sure no OS process outlives its record. A no-op
        // if it was already reaped.
        if let Some(h) = handle {
            if let Some(exec) = self.exec.as_mut() {
                let _ = exec.kill(h);
            }
        }
        Ok(())
    }

    /// Forcefully end a process. A real process is killed and reaped; a
    /// simulated one is just marked as killed.
    pub fn kill(&mut self, id: ProcId, now_ms: u64) -> Result<(), ManagerError> {
        self.note_time(now_ms);
        let record = self.table.get(id).ok_or(ManagerError::UnknownId)?;
        let status = match external_handle(&record.backend) {
            Some(h) => exec_of(&mut self.exec)?.kill(h)?,
            None => None,
        };
        // If the process happened to finish just before the kill, report
        // how it really ended; otherwise it died to SIGKILL.
        let (code, signal) = match status {
            Some(s) => (s.code, s.signal),
            None => (None, Some(SIGKILL_NUM)),
        };
        self.mark_exited(
            id,
            ExitInfo {
                code,
                signal,
                at_ms: now_ms,
            },
        )
    }

    /// Kill every process that has not exited. Call this before dropping
    /// the manager so the records say what happened; the executor also
    /// cleans up on drop as a last resort.
    pub fn shutdown(&mut self, now_ms: u64) {
        let live: Vec<ProcId> = self
            .table
            .list()
            .filter(|r| !matches!(r.state, ProcState::Exited(_)))
            .map(|r| r.id)
            .collect();
        for id in live {
            let _ = self.kill(id, now_ms);
        }
    }

    pub fn suspend(&mut self, id: ProcId) -> Result<(), ManagerError> {
        let record = self.table.get_mut(id).ok_or(ManagerError::UnknownId)?;
        record.transition(ProcState::Stopped)?;
        let handle = external_handle(&record.backend);
        let was_running = self.running == Some(id);
        if was_running {
            self.running = None;
        }
        self.sched.dequeue(id);
        // Only a process that was on the CPU needs stopping; Ready ones
        // are already stopped at the OS level.
        if was_running {
            if let Some(h) = handle {
                let stopped = exec_of(&mut self.exec).and_then(|e| Ok(e.stop(h)?));
                if stopped.is_err() {
                    self.lose(id);
                }
            }
        }
        Ok(())
    }

    pub fn resume(&mut self, id: ProcId, now_ms: u64) -> Result<(), ManagerError> {
        self.note_time(now_ms);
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
        let handle = self.table.get(id).and_then(|r| external_handle(&r.backend));
        if let Some(h) = handle {
            if let Some(exec) = self.exec.as_mut() {
                let _ = exec.kill(h);
            }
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

    /// Checks invariants I1-I8. Real assertions, not just documentation:
    /// every manager test calls this after every operation.
    pub fn check_invariants(&self) -> Result<(), String> {
        // The scheduler's own bookkeeping must be self-consistent.
        self.sched.check_invariants()?;

        // I1 + I2: every queued id exists, is Ready, and appears once.
        let queued = self.sched.queued();
        let mut seen = BTreeSet::new();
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

        // I8: every Ready process is queued. (With I1, queued exactly when
        // Ready.) A Ready process that is not queued would never run again.
        for r in self.table.list() {
            if r.state == ProcState::Ready && !seen.contains(&r.id) {
                return Err(format!("I8 violated: Ready id {} is not queued", r.id));
            }
        }

        // I5: stats and the table describe the same set of processes.
        if self.stats.len() != self.table.list().count()
            || self.table.list().any(|r| !self.stats.contains_key(&r.id))
        {
            return Err("I5 violated: stats and table hold different ids".to_string());
        }

        // I6: CPU charged plus CPU remaining always equals the burst (for
        // simulated processes; real ones decide their own burst).
        for r in self.table.list() {
            let Backend::Simulated {
                burst_ms,
                remaining_ms,
            } = r.backend
            else {
                continue;
            };
            let cpu = self.stats[&r.id].cpu_ms;
            if cpu + remaining_ms != burst_ms {
                return Err(format!(
                    "I6 violated: id {} cpu {cpu} + remaining {remaining_ms} != burst {burst_ms}",
                    r.id
                ));
            }
        }

        // I7: the executor and the manager agree on who is on the CPU. A
        // real process is running exactly when its record is Running, and
        // an Exited record's process is gone (reaped), never lingering.
        if let Some(exec) = &self.exec {
            for r in self.table.list() {
                let Backend::External { handle } = r.backend else {
                    continue;
                };
                let believed = exec.running(handle);
                let ok = match r.state {
                    ProcState::Exited(_) => believed.is_none(),
                    state => believed == Some(state == ProcState::Running),
                };
                if !ok {
                    return Err(format!(
                        "I7 violated: id {} is {:?} but the executor reports running = {believed:?}",
                        r.id, r.state
                    ));
                }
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
    use alloc::vec;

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
        let _a = m.add("a", 0, backend(), 0).unwrap();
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
        fn enqueue(&mut self, record: &mut ProcessRecord, _now_ms: u64) -> Result<(), QueueError> {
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

        assert!(heavy_v < 10_000 && light_v > 10_000);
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

    // --- real processes through an Executor (using a fake) ---

    use crate::executor::{ExecCall, ExecExit, FakeExecutor};
    use crate::scheduler::RoundRobinScheduler;

    fn with_fake() -> (Manager, FakeExecutor) {
        let fake = FakeExecutor::new();
        let m = Manager::with_executor(Box::new(FifoScheduler::new()), Box::new(fake.clone()));
        (m, fake)
    }

    fn handle_of(m: &Manager, id: ProcId) -> ExecHandle {
        match m.record(id).unwrap().backend {
            Backend::External { handle } => handle,
            _ => panic!("not an external process"),
        }
    }

    #[test]
    fn external_process_without_an_executor_is_an_error() {
        let mut m = Manager::new();
        assert_eq!(
            m.add_external("w", 0, 100, 0),
            Err(ManagerError::NoExecutor)
        );
    }

    #[test]
    fn add_external_spawns_it_stopped_and_ready() {
        let (mut m, fake) = with_fake();
        let a = m.add_external("w", 0, 250, 0).unwrap();
        assert_eq!(fake.calls(), vec![ExecCall::Spawn(250)]);
        assert_eq!(fake.running(handle_of(&m, a)), Some(false));
        assert_eq!(m.queue_order(), vec![a]);
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn bad_nice_never_spawns_a_process() {
        let (mut m, fake) = with_fake();
        assert_eq!(
            m.add_external("w", 99, 100, 0),
            Err(ManagerError::Table(TableError::InvalidNice))
        );
        assert!(fake.calls().is_empty());
    }

    #[test]
    fn dispatch_resumes_and_preempt_stops_the_real_process() {
        let (mut m, fake) = with_fake();
        let a = m.add_external("w", 0, 100, 0).unwrap();
        let h = handle_of(&m, a);

        m.dispatch_next(0);
        assert_eq!(fake.running(h), Some(true));
        assert!(m.check_invariants().is_ok());

        m.preempt(10);
        assert_eq!(fake.running(h), Some(false));
        assert!(m.check_invariants().is_ok());
        assert_eq!(
            fake.calls(),
            vec![ExecCall::Spawn(100), ExecCall::Resume(h), ExecCall::Stop(h)]
        );
    }

    #[test]
    fn suspending_a_running_process_stops_it_but_a_ready_one_needs_no_call() {
        let (mut m, fake) = with_fake();
        let a = m.add_external("a", 0, 100, 0).unwrap();
        let b = m.add_external("b", 0, 100, 0).unwrap();
        m.dispatch_next(0); // a runs

        m.suspend(b).unwrap(); // b is only Ready: nothing to stop
        assert!(!fake.calls().contains(&ExecCall::Stop(handle_of(&m, b))));

        m.suspend(a).unwrap(); // a is on the CPU: must be stopped
        assert!(fake.calls().contains(&ExecCall::Stop(handle_of(&m, a))));
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn tick_charges_wall_time_and_keeps_a_live_process_running() {
        let (mut m, _fake) = with_fake();
        let a = m.add_external("w", 0, 100, 0).unwrap();
        m.dispatch_next(0);

        assert_eq!(m.tick(10, 10), Ok(TickOutcome::Ran(a)));
        assert_eq!(m.stats(a).unwrap().cpu_ms, 10);
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn tick_notices_an_exit_and_records_its_status_and_reaps_it() {
        let (mut m, fake) = with_fake();
        let a = m.add_external("w", 0, 100, 0).unwrap();
        let h = handle_of(&m, a);
        m.dispatch_next(0);
        fake.finish(
            h,
            ExecExit {
                code: Some(3),
                signal: None,
            },
        );

        assert_eq!(m.tick(10, 10), Ok(TickOutcome::Exited(a)));

        match m.record(a).unwrap().state {
            ProcState::Exited(info) => {
                assert_eq!(info.code, Some(3));
                assert_eq!(info.signal, None);
                assert_eq!(info.at_ms, 10);
            }
            other => panic!("expected Exited, got {other:?}"),
        }
        assert_eq!(fake.live_count(), 0);
        assert_eq!(m.running(), None);
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn scheduler_preemption_applies_to_real_processes() {
        let fake = FakeExecutor::new();
        let mut m = Manager::with_executor(
            Box::new(RoundRobinScheduler::new(10).unwrap()),
            Box::new(fake.clone()),
        );
        let a = m.add_external("a", 0, 1_000, 0).unwrap();
        let b = m.add_external("b", 0, 1_000, 0).unwrap();
        m.dispatch_next(0);
        assert_eq!(m.tick(10, 10), Ok(TickOutcome::Preempted(a)));
        assert_eq!(m.dispatch_next(10), Some(b));
        assert_eq!(fake.running(handle_of(&m, a)), Some(false));
        assert_eq!(fake.running(handle_of(&m, b)), Some(true));
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn kill_ends_a_running_process_with_sigkill() {
        let (mut m, fake) = with_fake();
        let a = m.add_external("w", 0, 100, 0).unwrap();
        m.dispatch_next(0);

        m.kill(a, 5).unwrap();

        match m.record(a).unwrap().state {
            ProcState::Exited(info) => {
                assert_eq!(info.signal, Some(SIGKILL_NUM));
                assert_eq!(info.code, None);
            }
            other => panic!("expected Exited, got {other:?}"),
        }
        assert_eq!(fake.live_count(), 0);
        assert_eq!(m.running(), None);
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn killing_an_already_exited_process_is_an_error() {
        let (mut m, _fake) = with_fake();
        let a = m.add_external("w", 0, 100, 0).unwrap();
        m.kill(a, 1).unwrap();
        assert!(m.kill(a, 2).is_err());
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn remove_kills_the_real_process_too() {
        let (mut m, fake) = with_fake();
        let a = m.add_external("w", 0, 100, 0).unwrap();
        m.remove(a);
        assert_eq!(fake.live_count(), 0);
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn shutdown_kills_every_live_process_and_leaves_none_behind() {
        let (mut m, fake) = with_fake();
        let a = m.add_external("a", 0, 100, 0).unwrap();
        let b = m.add_external("b", 0, 100, 0).unwrap();
        let c = m.add_external("c", 0, 100, 0).unwrap();
        m.dispatch_next(0); // a running
        m.suspend(c).unwrap(); // c stopped

        m.shutdown(50);

        assert_eq!(fake.live_count(), 0);
        for id in [a, b, c] {
            assert!(matches!(m.record(id).unwrap().state, ProcState::Exited(_)));
        }
        assert!(m.is_idle());
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn a_process_that_vanishes_on_dispatch_is_recorded_as_lost() {
        let (mut m, fake) = with_fake();
        let a = m.add_external("w", 0, 100, 0).unwrap();
        fake.make_unreachable(handle_of(&m, a));

        assert_eq!(m.dispatch_next(7), None);

        match m.record(a).unwrap().state {
            ProcState::Exited(info) => {
                assert_eq!((info.code, info.signal), (None, None));
                assert_eq!(info.at_ms, 7);
            }
            other => panic!("expected Exited, got {other:?}"),
        }
        assert_eq!(m.running(), None);
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn a_process_that_vanishes_on_preempt_is_not_requeued() {
        let (mut m, fake) = with_fake();
        let a = m.add_external("w", 0, 100, 0).unwrap();
        m.dispatch_next(0);
        fake.make_unreachable(handle_of(&m, a));

        m.preempt(10);

        assert!(m.queue_order().is_empty());
        assert!(matches!(m.record(a).unwrap().state, ProcState::Exited(_)));
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn simulated_and_real_processes_can_share_one_manager() {
        let (mut m, fake) = with_fake();
        let sim = m.add("sim", 0, burst(2), 0).unwrap();
        let real = m.add_external("real", 0, 100, 0).unwrap();

        assert_eq!(m.dispatch_next(0), Some(sim));
        assert_eq!(m.tick(2, 2), Ok(TickOutcome::Exited(sim)));
        assert_eq!(m.dispatch_next(2), Some(real));
        assert_eq!(fake.running(handle_of(&m, real)), Some(true));
        assert!(m.check_invariants().is_ok());
    }

    // --- failures must never leave a process Ready but unqueued (I8) ---

    /// Accepts the first enqueue of each process, rejects every later one.
    struct RejectsRequeue {
        inner: FifoScheduler,
        seen: BTreeSet<ProcId>,
    }

    impl Scheduler for RejectsRequeue {
        fn name(&self) -> &'static str {
            "rejects-requeue"
        }
        fn enqueue(&mut self, record: &mut ProcessRecord, now_ms: u64) -> Result<(), QueueError> {
            if !self.seen.insert(record.id) {
                return Err(QueueError::AlreadyQueued);
            }
            self.inner.enqueue(record, now_ms)
        }
        fn dequeue(&mut self, id: ProcId) -> bool {
            self.inner.dequeue(id)
        }
        fn pick_next(&mut self) -> Option<ProcId> {
            self.inner.pick_next()
        }
        fn on_tick(&mut self, running: &ProcessRecord, ran_ms: u64) -> bool {
            self.inner.on_tick(running, ran_ms)
        }
        fn queued(&self) -> Vec<ProcId> {
            self.inner.queued()
        }
    }

    #[test]
    fn a_preempted_process_that_cannot_be_requeued_is_recorded_as_lost() {
        let mut m = Manager::with_scheduler(Box::new(RejectsRequeue {
            inner: FifoScheduler::new(),
            seen: BTreeSet::new(),
        }));
        let a = m.add("a", 0, backend(), 0).unwrap();
        m.dispatch_next(0);

        m.preempt(10);

        assert!(matches!(m.record(a).unwrap().state, ProcState::Exited(_)));
        assert!(m.is_idle());
        assert!(m.check_invariants().is_ok());
    }

    /// Hands back an id that is not Ready (here: a process that already
    /// exited), as a buggy policy might.
    struct HandsBackTheDead(Option<ProcId>);

    impl Scheduler for HandsBackTheDead {
        fn name(&self) -> &'static str {
            "hands-back-the-dead"
        }
        fn enqueue(&mut self, _r: &mut ProcessRecord, _now_ms: u64) -> Result<(), QueueError> {
            Ok(())
        }
        fn dequeue(&mut self, _id: ProcId) -> bool {
            false
        }
        fn pick_next(&mut self) -> Option<ProcId> {
            self.0.take()
        }
        fn on_tick(&mut self, _r: &ProcessRecord, _ran_ms: u64) -> bool {
            false
        }
        fn queued(&self) -> Vec<ProcId> {
            Vec::new()
        }
    }

    #[test]
    fn dispatching_a_non_ready_pick_does_not_start_it_and_keeps_invariants() {
        let mut m = Manager::with_scheduler(Box::new(HandsBackTheDead(None)));
        let a = m.add("a", 0, backend(), 0).unwrap();
        m.mark_exited(
            a,
            ExitInfo {
                code: Some(0),
                signal: None,
                at_ms: 1,
            },
        )
        .unwrap();
        m.sched = Box::new(HandsBackTheDead(Some(a)));

        assert_eq!(m.dispatch_next(2), None);

        assert_eq!(m.running(), None);
        assert!(matches!(m.record(a).unwrap().state, ProcState::Exited(_)));
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn a_ready_process_that_is_not_queued_is_caught_by_the_invariants() {
        let mut m = Manager::new();
        let a = m.add("a", 0, backend(), 0).unwrap();
        m.sched.dequeue(a); // bypass the manager: a is now Ready but unqueued
        let err = m.check_invariants().unwrap_err();
        assert!(err.contains("I8"), "got: {err}");
    }

    // --- limits and failure paths (D41, D42) ---

    #[test]
    fn the_process_limit_is_enforced_and_removing_one_frees_a_slot() {
        let mut m = Manager::new().with_max_processes(2);
        let a = m.add("a", 0, backend(), 0).unwrap();
        m.add("b", 0, backend(), 0).unwrap();
        let full = Err(ManagerError::Table(TableError::TooManyProcesses));
        assert_eq!(m.add("c", 0, backend(), 0), full);

        // Exited processes still take memory, so they still count.
        m.kill(a, 1).unwrap();
        assert_eq!(m.add("c", 0, backend(), 1), full);
        assert!(m.check_invariants().is_ok());

        m.remove(a);
        assert!(m.add("c", 0, backend(), 2).is_ok());
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn a_fork_bomb_stops_at_the_default_limit() {
        let mut m = Manager::new();
        let made = (0..10_000)
            .filter(|_| m.add("bomb", 0, backend(), 0).is_ok())
            .count();
        assert_eq!(made, crate::process_table::DEFAULT_MAX_PROCESSES);
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn an_overlong_name_is_refused_before_anything_is_spawned() {
        let (mut m, fake) = with_fake();
        let longest = "x".repeat(crate::process_table::MAX_NAME_BYTES);
        let too_long = longest.clone() + "x";
        let refused = Err(ManagerError::Table(TableError::NameTooLong));
        assert_eq!(m.add(too_long.clone(), 0, backend(), 0), refused);
        assert_eq!(m.add_external(too_long, 0, 100, 0), refused);
        assert!(fake.calls().is_empty());
        assert!(m.add(longest, 0, backend(), 0).is_ok());
    }

    #[test]
    fn at_the_limit_no_real_process_is_spawned() {
        let (m, fake) = with_fake();
        let mut m = m.with_max_processes(1);
        m.add_external("a", 0, 100, 0).unwrap();
        assert_eq!(
            m.add_external("b", 0, 100, 0),
            Err(ManagerError::Table(TableError::TooManyProcesses))
        );
        assert_eq!(fake.calls(), [ExecCall::Spawn(100)]);
        assert_eq!(fake.live_count(), 1);
    }

    /// A broken scheduler that refuses every process.
    struct Refuses;

    impl Scheduler for Refuses {
        fn name(&self) -> &'static str {
            "refuses"
        }
        fn enqueue(&mut self, _: &mut ProcessRecord, _: u64) -> Result<(), QueueError> {
            Err(QueueError::Corrupt)
        }
        fn dequeue(&mut self, _: ProcId) -> bool {
            false
        }
        fn pick_next(&mut self) -> Option<ProcId> {
            None
        }
        fn on_tick(&mut self, _: &ProcessRecord, _: u64) -> bool {
            false
        }
        fn queued(&self) -> Vec<ProcId> {
            Vec::new()
        }
    }

    /// Works, but knows that its own records are wrong.
    struct Confused(FifoScheduler);

    impl Scheduler for Confused {
        fn name(&self) -> &'static str {
            self.0.name()
        }
        fn enqueue(&mut self, r: &mut ProcessRecord, now: u64) -> Result<(), QueueError> {
            self.0.enqueue(r, now)
        }
        fn dequeue(&mut self, id: ProcId) -> bool {
            self.0.dequeue(id)
        }
        fn pick_next(&mut self) -> Option<ProcId> {
            self.0.pick_next()
        }
        fn on_tick(&mut self, r: &ProcessRecord, ran: u64) -> bool {
            self.0.on_tick(r, ran)
        }
        fn queued(&self) -> Vec<ProcId> {
            self.0.queued()
        }
        fn check_invariants(&self) -> Result<(), String> {
            Err("confused".to_string())
        }
    }

    #[test]
    fn a_schedulers_own_complaints_are_not_lost() {
        let m = Manager::with_scheduler(Box::new(Confused(FifoScheduler::new())));
        assert_eq!(m.check_invariants(), Err("confused".to_string()));
    }

    #[test]
    fn a_failed_enqueue_is_an_error_and_leaves_nothing_behind() {
        let mut m = Manager::with_scheduler(Box::new(Refuses));
        assert_eq!(
            m.add("a", 0, backend(), 0),
            Err(ManagerError::Queue(QueueError::Corrupt))
        );
        assert!(m.snapshot().is_empty());
        assert!(m.check_invariants().is_ok());
    }

    #[test]
    fn a_huge_tick_does_not_crash() {
        let (mut m, _fake) = with_fake();
        let id = m.add_external("w", 0, 100, 0).unwrap();
        m.dispatch_next(0);
        m.tick(u64::MAX, u64::MAX).unwrap();
        m.tick(u64::MAX, u64::MAX).unwrap();
        assert_eq!(m.stats(id).unwrap().cpu_ms, u64::MAX);
    }
}
