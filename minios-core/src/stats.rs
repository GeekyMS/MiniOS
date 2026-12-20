use alloc::string::String;
use alloc::vec::Vec;

use crate::process::ProcId;

/// Per-process accounting, kept apart from `ProcessRecord` so the record
/// holds only what the scheduler itself reads. All times are in ms on the
/// driver's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub created_ms: u64,
    pub first_run_ms: Option<u64>,
    /// CPU time charged so far.
    pub cpu_ms: u64,
    /// Set once the process exits.
    pub finished_ms: Option<u64>,
}

impl Stats {
    pub fn new(created_ms: u64) -> Self {
        Self {
            created_ms,
            first_run_ms: None,
            cpu_ms: 0,
            finished_ms: None,
        }
    }

    /// Time from creation to first getting the CPU.
    pub fn response_ms(&self) -> Option<u64> {
        Some(self.first_run_ms?.saturating_sub(self.created_ms))
    }

    /// Time from creation to exit.
    pub fn turnaround_ms(&self) -> Option<u64> {
        Some(self.finished_ms?.saturating_sub(self.created_ms))
    }

    // WHY: with no I/O, a process is either running or waiting in the
    // ready queue, so wait time is turnaround minus CPU time. Stopped time
    // counts as waiting here; revisit if suspend gets used in experiments.
    pub fn wait_ms(&self) -> Option<u64> {
        Some(self.turnaround_ms()?.saturating_sub(self.cpu_ms))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcMetrics {
    pub id: ProcId,
    pub name: String,
    pub cpu_ms: u64,
    pub wait_ms: u64,
    pub turnaround_ms: u64,
    pub response_ms: u64,
}

/// Results for every process that has exited, in id order. Averages are
/// integer ms (rounded down): the core avoids floating point so it stays
/// usable in a kernel.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Metrics {
    pub procs: Vec<ProcMetrics>,
    pub avg_wait_ms: u64,
    pub avg_turnaround_ms: u64,
    pub avg_response_ms: u64,
}

impl Metrics {
    pub fn from_procs(procs: Vec<ProcMetrics>) -> Self {
        let n = procs.len() as u64;
        if n == 0 {
            return Self::default();
        }
        let avg = |f: fn(&ProcMetrics) -> u64| procs.iter().map(f).fold(0, u64::saturating_add) / n;
        Self {
            avg_wait_ms: avg(|p| p.wait_ms),
            avg_turnaround_ms: avg(|p| p.turnaround_ms),
            avg_response_ms: avg(|p| p.response_ms),
            procs,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn derived_times_are_none_until_the_process_finishes() {
        let s = Stats::new(5);
        assert_eq!(s.response_ms(), None);
        assert_eq!(s.turnaround_ms(), None);
        assert_eq!(s.wait_ms(), None);
    }

    #[test]
    fn wait_is_turnaround_minus_cpu() {
        let s = Stats {
            created_ms: 10,
            first_run_ms: Some(25),
            cpu_ms: 20,
            finished_ms: Some(60),
        };
        assert_eq!(s.response_ms(), Some(15));
        assert_eq!(s.turnaround_ms(), Some(50));
        assert_eq!(s.wait_ms(), Some(30));
    }

    #[test]
    fn averages_of_no_processes_are_zero() {
        assert_eq!(Metrics::from_procs(vec![]), Metrics::default());
    }
}
