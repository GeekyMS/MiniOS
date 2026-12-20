use alloc::string::String;
use core::fmt;

use crate::executor::ExecHandle;

/// MiniOS's own process ID. Stable and never reused, unlike a host PID
/// (which the OS is free to recycle once a child is reaped). Kept as a
/// distinct type so the two can never be silently mixed up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProcId(u32);

impl ProcId {
    pub(crate) fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub fn get(self) -> u32 {
        self.0
    }
}

impl fmt::Display for ProcId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub at_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcState {
    Ready,
    Running,
    Stopped,
    Exited(ExitInfo),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransitionError {
    pub from: ProcState,
    pub to: ProcState,
}

impl fmt::Display for TransitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid transition: {:?} -> {:?}", self.from, self.to)
    }
}

impl core::error::Error for TransitionError {}

#[derive(Debug)]
pub enum Backend {
    /// A pretend process: the manager counts its burst down itself.
    Simulated { burst_ms: u64, remaining_ms: u64 },
    /// A real process outside MiniOS, reached through the `Executor`.
    External { handle: ExecHandle },
}

pub const NICE_MIN: i8 = -5;
pub const NICE_MAX: i8 = 5;
/// The weight of a nice-0 process. `vruntime` advances at the rate
/// `NICE_0_WEIGHT / weight`, so a nice-0 process's vruntime equals its
/// CPU time.
pub const NICE_0_WEIGHT: u32 = 1024;
/// `vruntime` is counted in virtual microseconds, not ms: at a 1 ms tick a
/// heavy process would otherwise round its vruntime increment down to 0.
pub const VRUNTIME_PER_MS: u64 = 1000;

// WHY: a narrow slice of Linux's 40-entry table (each nice step is about
// x1.25 in weight, nice 0 = 1024) rather than the whole thing. MiniOS only
// needs enough range to show weighted scheduling; indexed by `nice - NICE_MIN`.
const NICE_TO_WEIGHT: [u32; (NICE_MAX - NICE_MIN + 1) as usize] =
    [3121, 2501, 1991, 1586, 1277, 1024, 820, 655, 526, 423, 335];

/// The scheduling weight for a nice value, or `None` outside
/// `NICE_MIN..=NICE_MAX`.
pub fn nice_to_weight(nice: i8) -> Option<u32> {
    if !(NICE_MIN..=NICE_MAX).contains(&nice) {
        return None;
    }
    Some(NICE_TO_WEIGHT[(nice - NICE_MIN) as usize])
}

/// What the scheduler itself reads and writes. Accounting (cpu time,
/// timestamps) lives in `stats::Stats`, not here.
#[derive(Debug)]
pub struct ProcessRecord {
    pub id: ProcId,
    pub name: String,
    pub state: ProcState,
    pub nice: i8,
    pub weight: u32,
    pub vruntime: u64,
    pub backend: Backend,
}

impl ProcessRecord {
    pub(crate) fn new(id: ProcId, name: String, nice: i8, weight: u32, backend: Backend) -> Self {
        Self {
            id,
            name,
            state: ProcState::Ready,
            nice,
            weight,
            vruntime: 0,
            backend,
        }
    }

    // WHY: every legal transition is whitelisted in this one match, so
    // "can X happen from state Y" is always answerable by reading this
    // single function instead of auditing every call site that touches
    // `state`. Anything not listed here is rejected, including self-loops
    // like Ready -> Ready and anything leaving Exited (terminal).
    pub fn transition(&mut self, to: ProcState) -> Result<(), TransitionError> {
        use ProcState::*;
        let allowed = matches!(
            (self.state, to),
            (Ready, Running)
                | (Ready, Stopped)
                | (Ready, Exited(_))
                | (Running, Ready)
                | (Running, Stopped)
                | (Running, Exited(_))
                | (Stopped, Ready)
                | (Stopped, Exited(_))
        );
        if allowed {
            self.state = to;
            Ok(())
        } else {
            Err(TransitionError {
                from: self.state,
                to,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn record() -> ProcessRecord {
        ProcessRecord::new(
            ProcId::new(1),
            "a".into(),
            0,
            NICE_0_WEIGHT,
            Backend::Simulated {
                burst_ms: 100,
                remaining_ms: 100,
            },
        )
    }

    #[test]
    fn weight_table_anchors_nice_zero_at_1024_and_decreases_with_nice() {
        assert_eq!(nice_to_weight(0), Some(NICE_0_WEIGHT));
        let weights: Vec<u32> = (NICE_MIN..=NICE_MAX)
            .map(|n| nice_to_weight(n).unwrap())
            .collect();
        assert!(weights.windows(2).all(|w| w[0] > w[1]));
    }

    #[test]
    fn nice_outside_the_supported_range_has_no_weight() {
        assert_eq!(nice_to_weight(NICE_MIN - 1), None);
        assert_eq!(nice_to_weight(NICE_MAX + 1), None);
        assert_eq!(nice_to_weight(i8::MIN), None);
        assert_eq!(nice_to_weight(i8::MAX), None);
    }

    const EXIT: ProcState = ProcState::Exited(ExitInfo {
        code: Some(0),
        signal: None,
        at_ms: 0,
    });

    #[test]
    fn ready_to_running_succeeds() {
        let mut r = record();
        assert!(r.transition(ProcState::Running).is_ok());
        assert_eq!(r.state, ProcState::Running);
    }

    #[test]
    fn ready_to_stopped_succeeds() {
        let mut r = record();
        assert!(r.transition(ProcState::Stopped).is_ok());
    }

    #[test]
    fn ready_to_exited_succeeds() {
        let mut r = record();
        assert!(r.transition(EXIT).is_ok());
    }

    #[test]
    fn running_to_ready_succeeds_on_preempt() {
        let mut r = record();
        r.transition(ProcState::Running).unwrap();
        assert!(r.transition(ProcState::Ready).is_ok());
    }

    #[test]
    fn running_to_stopped_succeeds() {
        let mut r = record();
        r.transition(ProcState::Running).unwrap();
        assert!(r.transition(ProcState::Stopped).is_ok());
    }

    #[test]
    fn running_to_exited_succeeds() {
        let mut r = record();
        r.transition(ProcState::Running).unwrap();
        assert!(r.transition(EXIT).is_ok());
    }

    #[test]
    fn stopped_to_ready_succeeds_on_resume() {
        let mut r = record();
        r.transition(ProcState::Stopped).unwrap();
        assert!(r.transition(ProcState::Ready).is_ok());
    }

    #[test]
    fn stopped_to_exited_succeeds() {
        let mut r = record();
        r.transition(ProcState::Stopped).unwrap();
        assert!(r.transition(EXIT).is_ok());
    }

    #[test]
    fn stopped_to_running_is_rejected_must_go_through_ready() {
        let mut r = record();
        r.transition(ProcState::Stopped).unwrap();
        assert!(r.transition(ProcState::Running).is_err());
        assert_eq!(r.state, ProcState::Stopped);
    }

    #[test]
    fn ready_to_ready_is_rejected() {
        let mut r = record();
        assert!(r.transition(ProcState::Ready).is_err());
    }

    #[test]
    fn exited_is_terminal() {
        let mut r = record();
        r.transition(EXIT).unwrap();
        assert!(r.transition(ProcState::Ready).is_err());
        assert!(r.transition(ProcState::Running).is_err());
        assert!(r.transition(ProcState::Stopped).is_err());
        assert!(r.transition(EXIT).is_err());
    }
}
