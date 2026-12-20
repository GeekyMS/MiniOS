use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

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

// WHY: every method is forwarded by hand, including `check_invariants`. Its
// default says everything is fine, so leaving it out would hide problems.
impl<T: Scheduler + ?Sized> Scheduler for Box<T> {
    fn name(&self) -> &'static str {
        (**self).name()
    }
    fn enqueue(&mut self, record: &mut ProcessRecord, now_ms: u64) -> Result<(), QueueError> {
        (**self).enqueue(record, now_ms)
    }
    fn dequeue(&mut self, id: ProcId) -> bool {
        (**self).dequeue(id)
    }
    fn pick_next(&mut self) -> Option<ProcId> {
        (**self).pick_next()
    }
    fn on_tick(&mut self, running: &ProcessRecord, ran_ms: u64) -> bool {
        (**self).on_tick(running, ran_ms)
    }
    fn queued(&self) -> Vec<ProcId> {
        (**self).queued()
    }
    fn check_invariants(&self) -> Result<(), String> {
        (**self).check_invariants()
    }
}

/// A scheduler was given settings that make no sense.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigError {
    /// A Round Robin time slice must be at least 1 ms.
    ZeroSlice,
    /// CFS needs `0 < min_granularity_ms <= target_latency_ms`.
    BadCfsWindow,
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
    pub fn new(slice_ms: u64) -> Result<Self, ConfigError> {
        if slice_ms == 0 {
            return Err(ConfigError::ZeroSlice);
        }
        Ok(Self {
            queue: ReadyQueue::new(),
            slice_ms,
            ran_in_slice: 0,
        })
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
        self.ran_in_slice = self.ran_in_slice.saturating_add(ran_ms);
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

    #[test]
    fn a_zero_slice_is_rejected() {
        assert_eq!(
            RoundRobinScheduler::new(0).err(),
            Some(ConfigError::ZeroSlice)
        );
    }
}
