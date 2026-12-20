//! The wall-clock driver: like `Sim`, but time is real and the processes
//! are real. It reads the clock and sleeps, so it lives outside the
//! kernel-portable core, in the same layer as `Sim` and `OsExecutor`.
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use minios_core::manager::{Manager, ManagerError, TickOutcome};
use minios_core::process::ProcId;
use minios_core::stats::Metrics;

/// How a `run_until_idle` call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
    /// Every process exited.
    Finished,
    /// The stop flag was set (Ctrl-C); everything still alive was killed.
    Interrupted,
    /// The time limit passed; everything still alive was killed.
    TimedOut,
}

pub struct RealtimeDriver {
    manager: Manager,
    start: Instant,
    tick: Duration,
    /// The time up to which the running process has been charged. Each
    /// tick is charged from here, so no wall time between ticks is lost.
    charged_to_ms: u64,
}

impl RealtimeDriver {
    pub fn new(manager: Manager, tick_ms: u64) -> Self {
        assert!(tick_ms > 0, "tick must be at least 1 ms");
        Self {
            manager,
            start: Instant::now(),
            tick: Duration::from_millis(tick_ms),
            charged_to_ms: 0,
        }
    }

    /// Milliseconds since the driver was created.
    pub fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    pub fn manager(&self) -> &Manager {
        &self.manager
    }

    pub fn manager_mut(&mut self) -> &mut Manager {
        &mut self.manager
    }

    /// Start a real worker that will use `burst_ms` of CPU.
    pub fn spawn_worker(
        &mut self,
        name: impl Into<String>,
        nice: i8,
        burst_ms: u64,
    ) -> Result<ProcId, ManagerError> {
        let now = self.now_ms();
        self.manager.add_external(name, nice, burst_ms, now)
    }

    /// Dispatch if the CPU is free, sleep one tick, then charge the
    /// interval to whoever was running.
    pub fn step(&mut self) -> Result<TickOutcome, ManagerError> {
        // WHY: a process that keeps the CPU is charged from the end of the
        // previous tick, not from "now". Restarting the timer here would
        // drop the few microseconds between ticks (and, with millisecond
        // truncation, sometimes a whole ms) from its accounting.
        let t0 = if self.manager.running().is_some() {
            self.charged_to_ms
        } else {
            let now = self.now_ms();
            self.manager.dispatch_next(now);
            now
        };
        sleep(self.tick);
        let t1 = self.now_ms();
        self.charged_to_ms = t1;
        self.manager.tick(t1, t1.saturating_sub(t0))
    }

    /// Step until nothing is running or ready, `stop` is set, or `max_ms`
    /// has passed. On the last two, every process still alive is killed.
    pub fn run_until_idle(
        &mut self,
        max_ms: u64,
        stop: &AtomicBool,
    ) -> Result<RunEnd, ManagerError> {
        let end = loop {
            if self.manager.is_idle() {
                break RunEnd::Finished;
            }
            if stop.load(Ordering::SeqCst) {
                break RunEnd::Interrupted;
            }
            if self.now_ms() >= max_ms {
                break RunEnd::TimedOut;
            }
            self.step()?;
        };
        if end != RunEnd::Finished {
            let now = self.now_ms();
            self.manager.shutdown(now);
        }
        Ok(end)
    }

    pub fn metrics(&self) -> Metrics {
        self.manager.metrics()
    }
}
