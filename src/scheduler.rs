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
    /// scheduler computes its own queue key from the record.
    fn enqueue(&mut self, record: &ProcessRecord, now_ms: u64) -> Result<(), QueueError>;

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
    fn enqueue(&mut self, record: &ProcessRecord, now_ms: u64) -> Result<(), QueueError> {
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
