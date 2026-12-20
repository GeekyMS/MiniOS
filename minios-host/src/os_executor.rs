//! The real-process executor. This is driver-side code: it uses
//! `std::process` and OS signals, so it is deliberately outside the
//! kernel-portable core (see D1 and D16 in DECISIONS.md).
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Display;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use nix::errno::Errno;
use nix::sys::signal::{Signal, kill};
use nix::sys::wait::{WaitPidFlag, WaitStatus, waitpid};
use nix::unistd::Pid;

use minios_core::executor::{ExecError, ExecExit, ExecHandle, Executor};

fn os_err(e: impl Display) -> ExecError {
    ExecError::Os(e.to_string())
}

/// `waitpid`, retrying if a signal interrupts it.
fn wait(pid: Pid, flags: Option<WaitPidFlag>) -> Result<WaitStatus, Errno> {
    loop {
        match waitpid(pid, flags) {
            Err(Errno::EINTR) => continue,
            other => return other,
        }
    }
}

/// Like `wait`, but gives up after `limit` instead of blocking forever, so
/// a worker that never stops (or never starts) cannot freeze the scheduler.
fn wait_within(pid: Pid, flags: WaitPidFlag, limit: Duration) -> Result<WaitStatus, ExecError> {
    let deadline = Instant::now() + limit;
    loop {
        match wait(pid, Some(flags | WaitPidFlag::WNOHANG)).map_err(os_err)? {
            WaitStatus::StillAlive => {
                if Instant::now() >= deadline {
                    return Err(ExecError::Os(format!("timed out waiting for pid {pid}")));
                }
                std::thread::sleep(Duration::from_micros(200));
            }
            status => return Ok(status),
        }
    }
}

/// How long to wait for a worker to stop itself at startup / after SIGSTOP.
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

fn exit_of(status: WaitStatus) -> Option<ExecExit> {
    match status {
        WaitStatus::Exited(_, code) => Some(ExecExit {
            code: Some(code),
            signal: None,
        }),
        WaitStatus::Signaled(_, sig, _) => Some(ExecExit {
            code: None,
            signal: Some(sig as i32),
        }),
        _ => None,
    }
}

struct Entry {
    pid: Pid,
    /// What we last told the OS: true after SIGCONT, false after SIGSTOP.
    running: bool,
    /// An exit noticed while waiting for a stop, delivered on the next poll.
    pending_exit: Option<ExitSlot>,
}

/// An exit that was reaped while waiting for a stop, to be reported on the
/// next `poll_exit` (so the manager sees it at a tick like any other exit).
type ExitSlot = ExecExit;

struct Inner {
    worker: PathBuf,
    procs: BTreeMap<ExecHandle, Entry>,
    next: u64,
    stop_timeout: Duration,
}

// WHY: a process still in the table when the executor goes away is killed
// and reaped. This runs on normal drop and on panic unwinding, so a failing
// test or demo does not leave stopped workers behind. (It cannot run if
// MiniOS itself is SIGKILLed.)
impl Drop for Inner {
    fn drop(&mut self) {
        for entry in self.procs.values() {
            if entry.pending_exit.is_none() {
                let _ = kill(entry.pid, Signal::SIGKILL);
                let _ = wait(entry.pid, None);
            }
        }
    }
}

/// Runs each MiniOS process as a real `worker` process, controlled with
/// SIGSTOP/SIGCONT/SIGKILL and reaped with `waitpid`.
///
/// Cloning shares the same set of processes, so a test or demo can keep a
/// clone to inspect pids after handing one to the `Manager`.
#[derive(Clone)]
pub struct OsExecutor {
    inner: Rc<RefCell<Inner>>,
}

impl OsExecutor {
    pub fn new(worker: impl Into<PathBuf>) -> Self {
        Self {
            inner: Rc::new(RefCell::new(Inner {
                worker: worker.into(),
                procs: BTreeMap::new(),
                next: 0,
                stop_timeout: STOP_TIMEOUT,
            })),
        }
    }

    /// How long to wait for a worker to stop (at startup, or after
    /// SIGSTOP) before treating it as broken. Defaults to 5 s.
    pub fn with_stop_timeout(self, timeout: Duration) -> Self {
        self.inner.borrow_mut().stop_timeout = timeout;
        self
    }

    /// Where `cargo build` puts the `worker` binary, next to the running
    /// executable (one level up when running from `target/debug/deps`).
    pub fn locate_worker() -> Result<PathBuf, String> {
        let exe = std::env::current_exe().map_err(|e| format!("cannot find own path: {e}"))?;
        let mut dir = exe
            .parent()
            .ok_or("executable has no parent dir")?
            .to_path_buf();
        if dir.file_name().is_some_and(|n| n == "deps") {
            dir.pop();
        }
        let path = dir.join("worker");
        if Path::new(&path).is_file() {
            Ok(path)
        } else {
            Err(format!(
                "worker binary not found at {}; run `cargo build` first",
                path.display()
            ))
        }
    }

    /// OS pids of the processes still tracked, for tests and leak checks.
    pub fn pids(&self) -> Vec<u32> {
        self.inner
            .borrow()
            .procs
            .values()
            .map(|e| e.pid.as_raw() as u32)
            .collect()
    }

    /// Re-send SIGCONT to a process that should be running.
    ///
    /// WHY: on macOS a SIGCONT can be lost if it arrives just after the
    /// process reported a stop but before it has finished stopping; the
    /// process then sleeps forever with 0 CPU time, while we believe it is
    /// running. Measured: about 1 in 400 dispatches of a freshly spawned
    /// worker. SIGCONT is idempotent, so `poll_exit` sends it on every tick
    /// and a lost one costs at most a tick. Direct users of the executor
    /// that do not poll can call this themselves.
    pub fn nudge(&mut self, handle: ExecHandle) {
        if let Some(entry) = self.inner.borrow().procs.get(&handle) {
            if entry.running && entry.pending_exit.is_none() {
                let _ = kill(entry.pid, Signal::SIGCONT);
            }
        }
    }

    pub fn pid_of(&self, handle: ExecHandle) -> Option<u32> {
        self.inner
            .borrow()
            .procs
            .get(&handle)
            .map(|e| e.pid.as_raw() as u32)
    }
}

impl Executor for OsExecutor {
    fn spawn(&mut self, burst_ms: u64) -> Result<ExecHandle, ExecError> {
        let mut inner = self.inner.borrow_mut();
        // Own process group: a terminal Ctrl-C goes to MiniOS alone, which
        // then cleans its workers up itself.
        let child = Command::new(&inner.worker)
            .arg(burst_ms.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|e| ExecError::Os(format!("spawn {}: {e}", inner.worker.display())))?;
        let pid = Pid::from_raw(child.id() as i32);
        // The `Child` handle is dropped without waiting; we reap with
        // `waitpid` ourselves.
        drop(child);

        // The worker stops itself before doing any work. Wait until that
        // has happened, so it is genuinely stopped when we return.
        match wait_within(pid, WaitPidFlag::WUNTRACED, inner.stop_timeout) {
            Ok(WaitStatus::Stopped(..)) => {}
            Ok(other) => {
                // It already exited (and was reaped by that wait).
                return Err(ExecError::Os(format!(
                    "worker did not stop itself, got {other:?}"
                )));
            }
            Err(e) => {
                // Still alive but never stopped: do not leave it behind.
                let _ = kill(pid, Signal::SIGKILL);
                let _ = wait(pid, None);
                return Err(e);
            }
        }

        inner.next += 1;
        let handle = ExecHandle::new(inner.next);
        inner.procs.insert(
            handle,
            Entry {
                pid,
                running: false,
                pending_exit: None,
            },
        );
        Ok(handle)
    }

    fn resume(&mut self, handle: ExecHandle) -> Result<(), ExecError> {
        let mut inner = self.inner.borrow_mut();
        let entry = inner
            .procs
            .get_mut(&handle)
            .ok_or(ExecError::UnknownHandle)?;
        if entry.running {
            return Ok(());
        }
        // WHY: if the process already finished while being stopped (its
        // exit was reaped inside `stop`), there is nothing to signal; its
        // pid may even be reused. Report it as running so the manager's
        // next tick polls and delivers the real exit status.
        if entry.pending_exit.is_none() {
            kill(entry.pid, Signal::SIGCONT).map_err(os_err)?;
        }
        entry.running = true;
        Ok(())
    }

    // WHY: after SIGSTOP we wait (WUNTRACED) until the process is really
    // stopped, so once `stop` returns it cannot still be using the CPU.
    // The `running` guard matters: waiting for a stop that never comes
    // (stopping an already-stopped process) would block forever.
    fn stop(&mut self, handle: ExecHandle) -> Result<(), ExecError> {
        let mut inner = self.inner.borrow_mut();
        let limit = inner.stop_timeout;
        let entry = inner
            .procs
            .get_mut(&handle)
            .ok_or(ExecError::UnknownHandle)?;
        if !entry.running {
            return Ok(());
        }
        if entry.pending_exit.is_some() {
            entry.running = false; // already finished and reaped
            return Ok(());
        }
        kill(entry.pid, Signal::SIGSTOP).map_err(os_err)?;
        entry.running = false;
        match wait_within(entry.pid, WaitPidFlag::WUNTRACED, limit)? {
            WaitStatus::Stopped(..) => Ok(()),
            // It finished before the stop took effect; remember how, and
            // report it on the next poll.
            status => match exit_of(status) {
                Some(exit) => {
                    entry.pending_exit = Some(exit);
                    Ok(())
                }
                None => Err(ExecError::Os(format!("unexpected wait status {status:?}"))),
            },
        }
    }

    fn kill(&mut self, handle: ExecHandle) -> Result<Option<ExecExit>, ExecError> {
        let mut inner = self.inner.borrow_mut();
        let Some(entry) = inner.procs.remove(&handle) else {
            return Ok(None);
        };
        if let Some(exit) = entry.pending_exit {
            return Ok(Some(exit)); // already reaped
        }
        // SIGKILL ends a stopped process too. ESRCH just means it is gone.
        match kill(entry.pid, Signal::SIGKILL) {
            Ok(()) | Err(Errno::ESRCH) => {}
            Err(e) => return Err(os_err(e)),
        }
        match wait(entry.pid, None) {
            Ok(status) => Ok(exit_of(status)),
            Err(Errno::ECHILD) => Ok(None),
            Err(e) => Err(os_err(e)),
        }
    }

    fn poll_exit(&mut self, handle: ExecHandle) -> Result<Option<ExecExit>, ExecError> {
        let mut inner = self.inner.borrow_mut();
        let entry = inner
            .procs
            .get_mut(&handle)
            .ok_or(ExecError::UnknownHandle)?;
        if let Some(exit) = entry.pending_exit.take() {
            inner.procs.remove(&handle);
            return Ok(Some(exit));
        }
        match wait(entry.pid, Some(WaitPidFlag::WNOHANG)) {
            Ok(WaitStatus::StillAlive) => {
                // Still alive: make sure a running process really is (see
                // `nudge`).
                if entry.running {
                    let _ = kill(entry.pid, Signal::SIGCONT);
                }
                Ok(None)
            }
            Ok(status) => match exit_of(status) {
                Some(exit) => {
                    inner.procs.remove(&handle);
                    Ok(Some(exit))
                }
                None => Ok(None), // stopped/continued notices are not exits
            },
            Err(e) => {
                inner.procs.remove(&handle);
                Err(os_err(e))
            }
        }
    }

    fn running(&self, handle: ExecHandle) -> Option<bool> {
        self.inner.borrow().procs.get(&handle).map(|e| e.running)
    }
}
