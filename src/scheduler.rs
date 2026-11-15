use crate::process::{ProcId, ProcessRecord};
use crate::ready_queue::{QueueError, ReadyQueue};

/// A scheduling policy. It owns the ready collection and decides who runs
/// next and when the running process is preempted. `Manager` owns the
/// process table and the `running` slot, and calls these hooks as
/// processes change state.
///
/// Portability: nothing here reads a clock. Every time value is passed in
/// by the caller.
pub trait Scheduler {
    fn name(&self) -> &'static str;

    /// A process became Ready (newly added, resumed, or preempted). The
    /// scheduler computes its own queue key from the record, and may adjust
    /// the record (CFS clamps `vruntime` here).
    fn enqueue(&mut self, record: &mut ProcessRecord, now_ms: u64) -> Result<(), QueueError>;

    /// A process left the ready set without being dispatched (stopped,
    /// exited, or removed). Returns whether it was queued.
    fn dequeue(&mut self, id: ProcId) -> bool;

    /// Remove and return the next process to run.
    fn pick_next(&mut self) -> Option<ProcId>;

    /// The running process was just charged `ran_ms` of CPU. Return true
    /// to preempt it.
    fn on_tick(&mut self, running: &ProcessRecord, ran_ms: u64) -> bool;

    /// Ready processes in the order they would be picked.
    fn queued(&self) -> Vec<ProcId>;

    /// The scheduler's own consistency checks, called from
    /// `Manager::check_invariants`.
    fn check_invariants(&self) -> Result<(), String> {
        Ok(())
    }
}

/// First come, first served: runs each process to completion in arrival
/// order, never preempting.
pub struct FifoScheduler {
    queue: ReadyQueue,
}

impl FifoScheduler {
    pub fn new() -> Self {
        Self {
            queue: ReadyQueue::new(),
        }
    }
}

impl Default for FifoScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl Scheduler for FifoScheduler {
    fn name(&self) -> &'static str {
        "fifo"
    }

    // WHY: the key is the enqueue time. FIFO ignores it for ordering
    // (push_back), but it makes the queue contents readable when printed.
    fn enqueue(&mut self, record: &mut ProcessRecord, now_ms: u64) -> Result<(), QueueError> {
        self.queue.push_back(record.id, now_ms)
    }

    fn dequeue(&mut self, id: ProcId) -> bool {
        self.queue.remove(id)
    }

    fn pick_next(&mut self) -> Option<ProcId> {
        self.queue.pop_front()
    }

    fn on_tick(&mut self, _running: &ProcessRecord, _ran_ms: u64) -> bool {
        false
    }

    fn queued(&self) -> Vec<ProcId> {
        self.queue.iter().map(|(id, _)| id).collect()
    }
}

/// Round Robin: FIFO order, but a process that has run `slice_ms` while
/// others are waiting goes to the back of the queue.
pub struct RoundRobinScheduler {
    queue: ReadyQueue,
    slice_ms: u64,
    /// CPU used by the running process since it was dispatched.
    ran_in_slice: u64,
}

impl RoundRobinScheduler {
    pub fn new(slice_ms: u64) -> Self {
        assert!(slice_ms > 0, "time slice must be at least 1 ms");
        Self {
            queue: ReadyQueue::new(),
            slice_ms,
            ran_in_slice: 0,
        }
    }

    pub fn slice_ms(&self) -> u64 {
        self.slice_ms
    }
}

impl Scheduler for RoundRobinScheduler {
    fn name(&self) -> &'static str {
        "round-robin"
    }

    fn enqueue(&mut self, record: &mut ProcessRecord, now_ms: u64) -> Result<(), QueueError> {
        self.queue.push_back(record.id, now_ms)
    }

    fn dequeue(&mut self, id: ProcId) -> bool {
        self.queue.remove(id)
    }

    fn pick_next(&mut self) -> Option<ProcId> {
        self.ran_in_slice = 0;
        self.queue.pop_front()
    }

    // WHY: with nobody waiting, preempting would just re-dispatch the same
    // process, so the slice restarts instead. That avoids pointless
    // context switches without changing who runs when.
    fn on_tick(&mut self, _running: &ProcessRecord, ran_ms: u64) -> bool {
        self.ran_in_slice += ran_ms;
        if self.ran_in_slice < self.slice_ms {
            return false;
        }
        if self.queue.is_empty() {
            self.ran_in_slice = 0;
            return false;
        }
        true
    }

    fn queued(&self) -> Vec<ProcId> {
        self.queue.iter().map(|(id, _)| id).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::{Manager, TickOutcome};
    use crate::sim::Sim;

    fn rr_sim(slice_ms: u64) -> Sim {
        Sim::new(
            Manager::with_scheduler(Box::new(RoundRobinScheduler::new(slice_ms))),
            1,
        )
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
    #[should_panic(expected = "time slice")]
    fn a_zero_slice_is_rejected() {
        let _ = RoundRobinScheduler::new(0);
    }
}
