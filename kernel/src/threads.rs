//! Kernel threads. The scheduler core decides who runs; this carries it out.
use alloc::string::ToString;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use minios_core::cfs::{CfsConfig, CfsScheduler};
use minios_core::executor::{ExecError, ExecExit, ExecHandle, Executor};
use minios_core::manager::{Manager, ManagerError};
use minios_core::process::{Backend, ExitInfo, ProcId, ProcState};

use crate::arch;
use crate::arch::lock::{Lock, without_interrupts};
use crate::arch::memory::{Stack, THREADS};
use crate::arch::timer::now_us;
use crate::slots::Slots;

pub type Entry = fn(usize);

/// Tuned to the 10 ms tick (D62).
const CFS: CfsConfig = CfsConfig {
    target_latency_ms: 60,
    min_granularity_ms: 10,
};

/// The boot code's own stack, which runs when nobody else wants to.
const IDLE: usize = THREADS;

/// The stack pointer of every thread that is not running right now.
static PAUSED: [AtomicUsize; THREADS + 1] = [const { AtomicUsize::new(0) }; THREADS + 1];

/// Whether the boot code's idle loop has the processor.
static IDLE_RUNNING: AtomicBool = AtomicBool::new(false);

/// Who is on the processor. Never held while taking `SCHEDULE`.
static PROCESSOR: Lock<Option<Processor>> = Lock::new(None);
static SCHEDULE: Lock<Option<Schedule>> = Lock::new(None);

struct Processor {
    slots: Slots<THREADS>,
    stacks: [Stack; THREADS],
    /// Whose stack is in use.
    current: usize,
    /// Ended while on its own stack. Cleaned up after leaving it.
    leaving: Option<usize>,
}

impl Processor {
    /// Wipes the stack of an ended thread (D58) and frees its slot.
    fn clean_up(&mut self, slot: usize) {
        if let Some(memory) = self.stacks.get_mut(slot).and_then(Stack::memory) {
            DEEPEST.fetch_max(depth(memory), Ordering::Relaxed);
            memory.fill(0);
        }
        self.slots.free(slot);
    }
}

/// The most stack any ended thread used, in bytes.
static DEEPEST: AtomicUsize = AtomicUsize::new(0);

/// How much of a stack has been used: everything above the lowest word
/// that is not zero. Stacks start wiped, so this is its deepest point, give
/// or take a few words that happened to hold zero.
fn depth(memory: &[usize]) -> usize {
    let untouched = memory.iter().take_while(|&&w| w == 0).count();
    (memory.len() - untouched) * size_of::<usize>()
}

/// The most stack any thread has used so far, in bytes, not counting the
/// thread that asks.
#[cfg(feature = "test-programs")]
pub fn deepest_stack() -> usize {
    without_interrupts(|| {
        let live = processor(|p| {
            let current = p.current;
            let in_use: alloc::vec::Vec<usize> = (0..THREADS)
                .filter(|&slot| slot != current && p.slots.slot_in_use(slot))
                .collect();
            in_use
                .into_iter()
                .filter_map(|slot| p.stacks.get_mut(slot)?.memory().map(|m| depth(m)))
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0);
        live.max(DEEPEST.load(Ordering::Relaxed))
    })
}

struct Schedule {
    manager: Manager<CfsScheduler, KernelThreads>,
    /// Up to when the running thread has been charged for its time.
    charged_us: u64,
    /// Who sleeps until when, and whether `wake` may end it early.
    sleeping: [Option<(ProcId, u64, bool)>; THREADS],
    /// Woken before they paused: their next `pause` returns at once.
    woken: [Option<ProcId>; THREADS],
}

/// Carries out the scheduler core's decisions.
struct KernelThreads;

fn processor<T>(work: impl FnOnce(&mut Processor) -> T) -> Result<T, ExecError> {
    PROCESSOR.with(|p| p.as_mut().map(work).ok_or(ExecError::UnknownHandle))
}

impl Executor for KernelThreads {
    fn spawn(&mut self, _burst_ms: u64) -> Result<ExecHandle, ExecError> {
        Err(ExecError::Os("use threads::spawn".to_string()))
    }

    fn resume(&mut self, handle: ExecHandle) -> Result<(), ExecError> {
        match processor(|p| p.slots.set_running(handle, true))? {
            true => Ok(()),
            false => Err(ExecError::UnknownHandle),
        }
    }

    fn stop(&mut self, handle: ExecHandle) -> Result<(), ExecError> {
        match processor(|p| p.slots.set_running(handle, false))? {
            true => Ok(()),
            false => Err(ExecError::UnknownHandle),
        }
    }

    fn kill(&mut self, handle: ExecHandle) -> Result<Option<ExecExit>, ExecError> {
        processor(|p| {
            let slot = p.slots.end(handle)?;
            if slot == p.current {
                p.leaving = Some(slot);
            } else {
                p.clean_up(slot);
            }
            Some(ExecExit {
                code: None,
                signal: None,
            })
        })
    }

    /// Threads end by calling `exit`, so there is nothing to discover here.
    fn poll_exit(&mut self, handle: ExecHandle) -> Result<Option<ExecExit>, ExecError> {
        match self.running(handle) {
            Some(_) => Ok(None),
            None => Err(ExecError::UnknownHandle),
        }
    }

    fn running(&self, handle: ExecHandle) -> Option<bool> {
        processor(|p| p.slots.is_running(handle)).ok().flatten()
    }
}

impl Schedule {
    /// Charges the running thread for its time.
    ///
    /// `leaving` rounds up, so every turn costs something.
    // WHY: charging only at ticks would let a thread run for free by always
    // giving up the processor just before one.
    fn charge(&mut self, now_us: u64, leaving: bool) {
        let used = now_us.saturating_sub(self.charged_us);
        let ms = if leaving {
            used.div_ceil(1000).max(1)
        } else {
            used / 1000
        };
        self.charged_us = self.charged_us.saturating_add(ms * 1000);
        if let Err(e) = self.manager.tick(now_us / 1000, ms) {
            panic!("scheduler: {e:?}");
        }
    }

    fn pick_if_idle(&mut self, now_us: u64) {
        if self.manager.running().is_none() {
            self.manager.dispatch_next(now_us / 1000);
            self.charged_us = now_us;
        }
    }

    fn sleep(&mut self, now_us: u64, ms: u64, wakeable: bool) {
        let Some(id) = self.manager.running() else {
            return;
        };
        self.charge(now_us, true);
        let until = now_us.saturating_add(ms.saturating_mul(1000));
        // There are as many places as threads, so one is always free.
        let place = self.sleeping.iter_mut().find(|p| p.is_none());
        if let Some(place) = place
            && self.manager.suspend(id).is_ok()
        {
            *place = Some((id, until, wakeable));
        }
    }

    fn wake(&mut self, id: ProcId, now_us: u64) {
        let paused = self
            .sleeping
            .iter_mut()
            .find(|p| matches!(p, Some((who, _, true)) if *who == id));
        if let Some(place) = paused {
            *place = None;
            if let Err(e) = self.manager.resume(id, now_us / 1000) {
                panic!("cannot wake thread {id}: {e:?}");
            }
        } else if self.manager.record(id).is_some()
            && !self.woken.contains(&Some(id))
            && let Some(w) = self.woken.iter_mut().find(|w| w.is_none())
        {
            // WHY: only for threads that exist. A thread that ended keeps no
            // place, so there is always one free for each live thread, and
            // a wake is never lost for lack of room.
            *w = Some(id);
        }
    }

    fn wake_sleepers(&mut self, now_us: u64) {
        for place in &mut self.sleeping {
            if let Some((id, until, _)) = *place
                && until <= now_us
            {
                *place = None;
                if let Err(e) = self.manager.resume(id, now_us / 1000) {
                    panic!("cannot wake thread {id}: {e:?}");
                }
            }
        }
    }

    /// The handle of the thread the scheduler wants on the processor.
    fn chosen(&self) -> Option<ExecHandle> {
        match self.manager.record(self.manager.running()?)?.backend {
            Backend::External { handle } => Some(handle),
            Backend::Simulated { .. } => None,
        }
    }
}

/// Lets `change` update the schedule, then continues whoever is now chosen.
/// Returns once this thread is chosen again.
fn reschedule(change: impl FnOnce(&mut Schedule, u64)) {
    without_interrupts(|| {
        let now = now_us();
        let chosen = SCHEDULE.with(|s| {
            let s = s.as_mut()?;
            change(s, now);
            s.pick_if_idle(now);
            Some(s.chosen())
        });
        // Before `start` there is nobody to switch to.
        let Some(chosen) = chosen else {
            return;
        };
        let places = processor(|p| {
            let next = chosen.and_then(|h| p.slots.find(h)).unwrap_or(IDLE);
            let previous = core::mem::replace(&mut p.current, next);
            IDLE_RUNNING.store(next == IDLE, Ordering::Relaxed);
            (previous != next).then_some((previous, next))
        });
        if let Ok(Some((previous, next))) = places
            && let (Some(save), Some(load)) = (PAUSED.get(previous), PAUSED.get(next))
        {
            arch::switch(save, load.load(Ordering::Relaxed));
            after_switch();
        }
    });
}

/// Every thread does this as soon as it gets the processor.
fn after_switch() {
    let _ = processor(|p| {
        if let Some(slot) = p.leaving.take() {
            p.clean_up(slot);
        }
    });
}

pub fn start() -> Result<(), &'static str> {
    let stacks = Stack::take_all().ok_or("already started")?;
    IDLE_RUNNING.store(true, Ordering::Relaxed);
    let scheduler = CfsScheduler::new(CFS).map_err(|_| "bad scheduler settings")?;
    PROCESSOR.with(|p| {
        *p = Some(Processor {
            slots: Slots::new(),
            stacks,
            current: IDLE,
            leaving: None,
        });
    });
    SCHEDULE.with(|s| {
        *s = Some(Schedule {
            manager: Manager::with_parts(scheduler, KernelThreads),
            charged_us: 0,
            sleeping: [None; THREADS],
            woken: [None; THREADS],
        });
    });
    Ok(())
}

/// What the first switch to a new thread loads: registers x19 to x30. See
/// `context.s`.
fn first_frame(entry: Entry, argument: usize) -> [usize; 12] {
    let mut registers = [0; 12];
    registers[0] = entry as usize;
    registers[1] = argument;
    registers[11] = arch::thread_start();
    registers
}

/// Adds a thread, or says why not. Running out of threads or memory is
/// refused, never a crash (D57).
pub fn spawn(name: &str, nice: i8, entry: Entry, argument: usize) -> Result<ProcId, ManagerError> {
    let refused = |why: &str| ManagerError::Exec(ExecError::Os(why.to_string()));
    without_interrupts(|| {
        let handle = processor(|p| {
            let (slot, handle) = p.slots.claim()?;
            let frame = first_frame(entry, argument);
            let ready = p.stacks.get_mut(slot).and_then(|stack| {
                stack.memory()?.last_chunk_mut().map(|m| *m = frame)?;
                PAUSED
                    .get(slot)?
                    .store(stack.top() - size_of_val(&frame), Ordering::Relaxed);
                Some(())
            });
            if ready.is_none() {
                p.slots.end(handle);
                p.slots.free(slot);
                return None;
            }
            Some(handle)
        })?
        .ok_or_else(|| refused("no room for another thread"))?;

        let added = SCHEDULE.with(|s| {
            let s = s.as_mut().ok_or(ManagerError::NoExecutor)?;
            s.manager
                .add(name, nice, Backend::External { handle }, now_us() / 1000)
        });
        if added.is_err() {
            let _ = KernelThreads.kill(handle);
        }
        added
    })
}

/// The first thing a new thread does.
pub fn begin(entry: Entry, argument: usize) -> ! {
    after_switch();
    arch::enable_interrupts();
    entry(argument);
    exit()
}

/// Ends the calling thread.
pub fn exit() -> ! {
    reschedule(|s, now| {
        let Some(id) = s.manager.running() else {
            panic!("the idle loop tried to end");
        };
        s.charge(now, true);
        let info = ExitInfo {
            code: Some(0),
            signal: None,
            at_ms: now / 1000,
        };
        for w in s.woken.iter_mut().filter(|w| **w == Some(id)) {
            *w = None;
        }
        if let Err(e) = s.manager.mark_exited(id, info) {
            panic!("cannot end thread {id}: {e:?}");
        }
        s.manager.remove(id);
    });
    panic!("an ended thread was continued")
}

/// Offers the processor to the others.
pub fn give_way() {
    reschedule(|s, now| {
        if s.manager.running().is_some() {
            s.charge(now, true);
            s.manager.preempt(now / 1000);
        }
    });
}

/// Pauses the calling thread for at least this long.
pub fn sleep_ms(ms: u64) {
    reschedule(|s, now| s.sleep(now, ms, false));
}

/// Waits with no time limit, for `pause`.
pub const FOREVER: u64 = u64::MAX;

/// Pauses the calling thread for up to `ms`, or until another calls `wake`
/// for it. A `wake` that came first is not lost: this returns at once. It
/// may also return early for an old `wake`, so callers check why they woke.
pub fn pause(ms: u64) {
    reschedule(|s, now| {
        let Some(id) = s.manager.running() else {
            return;
        };
        if let Some(w) = s.woken.iter_mut().find(|w| **w == Some(id)) {
            *w = None;
            return;
        }
        s.sleep(now, ms, true);
    });
}

/// Ends a `pause` early, or makes the thread's next one return at once.
pub fn wake(id: ProcId) {
    reschedule(|s, now| s.wake(id, now));
}

/// Like `wake`, for the interrupt handler: the switch, if any, waits for
/// `switch_if_needed`, so that one interrupt switches threads at most once.
pub fn wake_from_interrupt(id: ProcId) {
    let now = now_us();
    SCHEDULE.with(|s| {
        if let Some(s) = s.as_mut() {
            s.wake(id, now);
        }
    });
}

/// Hands the processor to a thread `wake_from_interrupt` woke, if the idle
/// loop has it.
pub fn switch_if_needed() {
    reschedule(|_, _| {});
}

/// The thread on the processor, or `None` for the idle loop.
pub fn current() -> Option<ProcId> {
    SCHEDULE.with(|s| s.as_ref()?.manager.running())
}

/// Called at every timer tick, with interrupts paused.
pub fn on_tick() {
    reschedule(|s, now| {
        s.wake_sleepers(now);
        if s.manager.running().is_some() {
            s.charge(now, false);
        }
    });
}

/// Whether the code running now is the idle loop. It only gets the
/// processor when no thread wants it, so it must never make threads wait.
pub fn idle_is_running() -> bool {
    IDLE_RUNNING.load(Ordering::Relaxed)
}

/// What the boot code does from now on: sleep whenever nobody needs the
/// processor.
pub fn idle() -> ! {
    loop {
        arch::wait_for_interrupt();
    }
}

/// How much processor time a thread has had, or `None` if it has ended.
pub fn cpu_ms(id: ProcId) -> Option<u64> {
    SCHEDULE.with(|s| {
        let s = s.as_ref()?;
        let record = s.manager.record(id)?;
        if matches!(record.state, ProcState::Exited(_)) {
            return None;
        }
        Some(s.manager.stats(id)?.cpu_ms)
    })
}

/// The scheduler core's own checks, and how many threads exist.
#[cfg(feature = "test-threads")]
pub fn check() -> Result<usize, alloc::string::String> {
    without_interrupts(|| {
        SCHEDULE.with(|s| match s {
            Some(s) => s.manager.check_invariants(),
            None => Ok(()),
        })?;
        Ok(processor(|p| p.slots.in_use()).unwrap_or(0))
    })
}
