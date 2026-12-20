use alloc::boxed::Box;
use alloc::string::String;
use core::fmt;

/// Opaque token for a process that lives outside MiniOS. Only the
/// `Executor` that issued it knows what it refers to (an OS pid, a kernel
/// task, a fake).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExecHandle(u64);

impl ExecHandle {
    pub fn new(raw: u64) -> Self {
        Self(raw)
    }

    pub fn get(self) -> u64 {
        self.0
    }
}

/// How an external process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecExit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

/// The signal number reported for a process that was force-killed
/// (SIGKILL is 9 on both Linux and macOS).
pub const SIGKILL_NUM: i32 = 9;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecError {
    /// The executor has no such process (never existed, or already reaped).
    UnknownHandle,
    /// The OS refused or failed; the message says why.
    Os(String),
}

impl fmt::Display for ExecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExecError::UnknownHandle => write!(f, "unknown process handle"),
            ExecError::Os(msg) => write!(f, "os error: {msg}"),
        }
    }
}

impl core::error::Error for ExecError {}

/// Starts, stops and reaps processes outside MiniOS. `Manager` calls this
/// when a process changes state; the core never touches the OS itself.
///
/// Contract: a process is "running" at the executor exactly when the
/// manager considers it Running. `spawn` leaves it stopped.
pub trait Executor {
    /// Create a process that will use `burst_ms` of CPU, and leave it
    /// stopped (not running yet).
    fn spawn(&mut self, burst_ms: u64) -> Result<ExecHandle, ExecError>;

    /// Let it run. Does nothing if it is already running.
    fn resume(&mut self, handle: ExecHandle) -> Result<(), ExecError>;

    /// Take it off the CPU, returning only once it is no longer running.
    /// Does nothing if it is already stopped.
    fn stop(&mut self, handle: ExecHandle) -> Result<(), ExecError>;

    /// Terminate and reap it. Idempotent: an unknown or already-reaped
    /// handle is `Ok(None)`. Returns how it ended if it was reaped now.
    fn kill(&mut self, handle: ExecHandle) -> Result<Option<ExecExit>, ExecError>;

    /// Non-blocking: has it exited? Once this returns `Some`, the process
    /// is reaped and the handle is forgotten.
    fn poll_exit(&mut self, handle: ExecHandle) -> Result<Option<ExecExit>, ExecError>;

    /// Whether the executor believes the process is running, or `None` if
    /// it no longer knows the handle. Used by the manager's invariants.
    fn running(&self, handle: ExecHandle) -> Option<bool>;
}

impl<T: Executor + ?Sized> Executor for Box<T> {
    fn spawn(&mut self, burst_ms: u64) -> Result<ExecHandle, ExecError> {
        (**self).spawn(burst_ms)
    }
    fn resume(&mut self, handle: ExecHandle) -> Result<(), ExecError> {
        (**self).resume(handle)
    }
    fn stop(&mut self, handle: ExecHandle) -> Result<(), ExecError> {
        (**self).stop(handle)
    }
    fn kill(&mut self, handle: ExecHandle) -> Result<Option<ExecExit>, ExecError> {
        (**self).kill(handle)
    }
    fn poll_exit(&mut self, handle: ExecHandle) -> Result<Option<ExecExit>, ExecError> {
        (**self).poll_exit(handle)
    }
    fn running(&self, handle: ExecHandle) -> Option<bool> {
        (**self).running(handle)
    }
}

#[cfg(test)]
pub use fake::{ExecCall, FakeExecutor};

// Compiled for tests only, so it never ends up in the kernel.
#[cfg(test)]
mod fake {
    use alloc::collections::BTreeMap;
    use alloc::rc::Rc;
    use alloc::string::ToString;
    use alloc::vec::Vec;
    use core::cell::RefCell;

    use super::{ExecError, ExecExit, ExecHandle, Executor, SIGKILL_NUM};

    /// One call made on a `FakeExecutor`, in order.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ExecCall {
        Spawn(u64),
        Resume(ExecHandle),
        Stop(ExecHandle),
        Kill(ExecHandle),
    }

    #[derive(Debug)]
    struct FakeProc {
        running: bool,
        exit: Option<ExecExit>,
        unreachable: bool,
    }

    #[derive(Debug, Default)]
    struct FakeInner {
        next: u64,
        procs: BTreeMap<ExecHandle, FakeProc>,
        calls: Vec<ExecCall>,
    }

    /// An in-memory executor for tests and demos. Cloning it shares the same
    /// state, so a test can hand one clone to `Manager` and keep another to
    /// script exits and inspect the calls.
    #[derive(Debug, Clone, Default)]
    pub struct FakeExecutor {
        inner: Rc<RefCell<FakeInner>>,
    }

    impl FakeExecutor {
        pub fn new() -> Self {
            Self::default()
        }

        /// Make the process report `exit` the next time it is polled.
        pub fn finish(&self, handle: ExecHandle, exit: ExecExit) {
            if let Some(p) = self.inner.borrow_mut().procs.get_mut(&handle) {
                p.exit = Some(exit);
            }
        }

        /// Make `resume` and `stop` on this process fail, as if it had vanished.
        pub fn make_unreachable(&self, handle: ExecHandle) {
            if let Some(p) = self.inner.borrow_mut().procs.get_mut(&handle) {
                p.unreachable = true;
            }
        }

        pub fn calls(&self) -> Vec<ExecCall> {
            self.inner.borrow().calls.clone()
        }

        pub fn live_count(&self) -> usize {
            self.inner.borrow().procs.len()
        }
    }

    impl Executor for FakeExecutor {
        fn spawn(&mut self, burst_ms: u64) -> Result<ExecHandle, ExecError> {
            let mut inner = self.inner.borrow_mut();
            inner.next += 1;
            let handle = ExecHandle::new(inner.next);
            inner.procs.insert(
                handle,
                FakeProc {
                    running: false,
                    exit: None,
                    unreachable: false,
                },
            );
            inner.calls.push(ExecCall::Spawn(burst_ms));
            Ok(handle)
        }

        fn resume(&mut self, handle: ExecHandle) -> Result<(), ExecError> {
            let mut inner = self.inner.borrow_mut();
            inner.calls.push(ExecCall::Resume(handle));
            let p = inner
                .procs
                .get_mut(&handle)
                .ok_or(ExecError::UnknownHandle)?;
            if p.unreachable {
                return Err(ExecError::Os("process vanished".to_string()));
            }
            p.running = true;
            Ok(())
        }

        fn stop(&mut self, handle: ExecHandle) -> Result<(), ExecError> {
            let mut inner = self.inner.borrow_mut();
            inner.calls.push(ExecCall::Stop(handle));
            let p = inner
                .procs
                .get_mut(&handle)
                .ok_or(ExecError::UnknownHandle)?;
            if p.unreachable {
                return Err(ExecError::Os("process vanished".to_string()));
            }
            p.running = false;
            Ok(())
        }

        fn kill(&mut self, handle: ExecHandle) -> Result<Option<ExecExit>, ExecError> {
            let mut inner = self.inner.borrow_mut();
            inner.calls.push(ExecCall::Kill(handle));
            Ok(inner.procs.remove(&handle).map(|p| {
                p.exit.unwrap_or(ExecExit {
                    code: None,
                    signal: Some(SIGKILL_NUM),
                })
            }))
        }

        fn poll_exit(&mut self, handle: ExecHandle) -> Result<Option<ExecExit>, ExecError> {
            let mut inner = self.inner.borrow_mut();
            let Some(p) = inner.procs.get(&handle) else {
                return Err(ExecError::UnknownHandle);
            };
            match p.exit {
                Some(exit) => {
                    inner.procs.remove(&handle);
                    Ok(Some(exit))
                }
                None => Ok(None),
            }
        }

        fn running(&self, handle: ExecHandle) -> Option<bool> {
            self.inner.borrow().procs.get(&handle).map(|p| p.running)
        }
    }
}
