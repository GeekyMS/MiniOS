//! Data shared between threads and interrupt handlers (D64).
#[cfg(not(feature = "pi4"))]
use core::cell::UnsafeCell;
#[cfg(not(feature = "pi4"))]
use core::sync::atomic::{AtomicBool, Ordering};

/// Runs `work` without being interrupted, so also without switching threads.
pub fn without_interrupts<T>(work: impl FnOnce() -> T) -> T {
    let before = super::interrupts_off();
    let result = work();
    super::restore_interrupts(before);
    result
}

#[cfg(not(feature = "pi4"))]
pub struct Lock<T> {
    /// With one core and interrupts paused this is never found set, unless
    /// code inside a lock takes the same lock again.
    busy: AtomicBool,
    value: UnsafeCell<T>,
}

#[cfg(not(feature = "pi4"))]
// SAFETY: `with` lets only one user at a time reach the value.
// Necessary: Rust has no safe way to share changeable data that is not a
// plain number.
unsafe impl<T: Send> Sync for Lock<T> {}

#[cfg(not(feature = "pi4"))]
impl<T> Lock<T> {
    pub const fn new(value: T) -> Self {
        Self {
            busy: AtomicBool::new(false),
            value: UnsafeCell::new(value),
        }
    }

    pub fn with<R>(&self, work: impl FnOnce(&mut T) -> R) -> R {
        match self.try_with(work) {
            Some(result) => result,
            None => panic!("a lock was taken twice"),
        }
    }

    /// Like `with`, but if the lock is already taken (by the code a crash
    /// interrupted), does nothing and returns `None`.
    pub fn try_with<R>(&self, work: impl FnOnce(&mut T) -> R) -> Option<R> {
        without_interrupts(|| {
            if self.busy.swap(true, Ordering::Acquire) {
                return None;
            }
            // SAFETY: `busy` was clear and is now set, so this is the only
            // reference until it is cleared below.
            let result = work(unsafe { &mut *self.value.get() });
            self.busy.store(false, Ordering::Release);
            Some(result)
        })
    }
}
