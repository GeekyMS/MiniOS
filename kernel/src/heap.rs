//! Decides which part of the kernel heap each allocation gets. It only deals
//! in offsets; `arch::memory` turns those into memory.
//!
//! The records are kept here, away from the memory being handed out, so
//! writing past the end of an allocation cannot corrupt them.
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};

/// Every allocation is a whole number of units.
pub const UNIT: usize = 32;
/// The heap starts on a page, so it can promise no more than that.
const MAX_ALIGN: usize = 4096;

const FREE: u8 = 0;
/// First unit of an allocation.
const START: u8 = 1;
/// The rest of one.
const MORE: u8 = 2;

pub struct Heap<const UNITS: usize> {
    units: [AtomicU8; UNITS],
    used: AtomicUsize,
    /// Where to start looking.
    next: AtomicUsize,
    /// Set while the records are being changed.
    busy: AtomicBool,
}

/// The memory being freed is not an allocation of that size: a kernel bug.
#[derive(Debug, PartialEq, Eq)]
pub struct BadFree;

impl<const UNITS: usize> Heap<UNITS> {
    pub const fn new() -> Self {
        Self {
            units: [const { AtomicU8::new(FREE) }; UNITS],
            used: AtomicUsize::new(0),
            next: AtomicUsize::new(0),
            busy: AtomicBool::new(false),
        }
    }

    pub fn used_bytes(&self) -> usize {
        self.used.load(Ordering::Relaxed) * UNIT
    }

    // WHY: no lock yet, because nothing can run in between except interrupt
    // handlers, and those must not allocate. If one does, stop rather than
    // corrupt the records. B4 brings real locks.
    fn exclusively<T>(&self, work: impl FnOnce() -> T) -> T {
        if self.busy.swap(true, Ordering::Acquire) {
            panic!("the heap was used while already in use");
        }
        let result = work();
        self.busy.store(false, Ordering::Release);
        result
    }

    fn is_free(&self, unit: usize) -> bool {
        self.units
            .get(unit)
            .is_some_and(|u| u.load(Ordering::Relaxed) == FREE)
    }

    fn mark(&self, start: usize, count: usize, first: u8, rest: u8) {
        for (i, unit) in self.units.iter().skip(start).take(count).enumerate() {
            unit.store(if i == 0 { first } else { rest }, Ordering::Relaxed);
        }
    }

    /// The first run of `count` free units that starts in `from..to`.
    fn find(&self, from: usize, to: usize, count: usize, step: usize) -> Option<usize> {
        let mut start = from.checked_next_multiple_of(step)?;
        while start < to {
            match (start..start.checked_add(count)?).rfind(|&u| !self.is_free(u)) {
                None => return Some(start),
                Some(taken) => start = (taken + 1).checked_next_multiple_of(step)?,
            }
        }
        None
    }

    /// The offset of a free block, or `None` if there is no room.
    pub fn allocate(&self, size: usize, align: usize) -> Option<usize> {
        if align > MAX_ALIGN {
            return None;
        }
        let count = size.max(1).div_ceil(UNIT);
        if count > UNITS {
            return None;
        }
        let step = align.div_ceil(UNIT).max(1);
        self.exclusively(|| {
            let next = self.next.load(Ordering::Relaxed);
            let start = self
                .find(next, UNITS, count, step)
                .or_else(|| self.find(0, next, count, step))?;
            self.mark(start, count, START, MORE);
            self.used.fetch_add(count, Ordering::Relaxed);
            self.next.store(start + count, Ordering::Relaxed);
            Some(start * UNIT)
        })
    }

    /// Gives a block back. `wipe` is told how many bytes to clear, and runs
    /// only if the block is real.
    pub fn free(
        &self,
        offset: usize,
        size: usize,
        wipe: impl FnOnce(usize),
    ) -> Result<(), BadFree> {
        let count = size.max(1).div_ceil(UNIT);
        let start = offset / UNIT;
        let state = |unit: usize| self.units.get(unit).map(|u| u.load(Ordering::Relaxed));
        self.exclusively(|| {
            let end = start.checked_add(count).ok_or(BadFree)?;
            let exact = offset.is_multiple_of(UNIT)
                && end <= UNITS
                && state(start) == Some(START)
                && (start + 1..end).all(|u| state(u) == Some(MORE))
                && state(end) != Some(MORE);
            if !exact {
                return Err(BadFree);
            }
            wipe(count * UNIT);
            self.mark(start, count, FREE, FREE);
            self.used.fetch_sub(count, Ordering::Relaxed);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_never_overlap_and_everything_can_be_freed() {
        // Random sizes, alignments and lifetimes, checked against a plain
        // map of who holds which byte.
        let h = Heap::<512>::new();
        let mut live: Vec<(usize, usize)> = Vec::new();
        let mut seed = 12345u64;
        let mut random = |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let mut refused = 0;
        for _ in 0..20_000 {
            if random(5) < 3 {
                let (size, align) = (1 + random(900), 1 << random(10));
                let Some(at) = h.allocate(size, align) else {
                    refused += 1;
                    continue;
                };
                assert!(at.is_multiple_of(align) && at + size <= 512 * UNIT);
                for &(other, len) in &live {
                    assert!(at + size <= other || other + len <= at, "overlap");
                }
                live.push((at, size));
            } else if !live.is_empty() {
                let (at, size) = live.swap_remove(random(live.len()));
                h.free(at, size, |_| ()).unwrap();
            }
        }
        assert!(refused > 0, "never got full, so that was not tested");
        for (at, size) in live {
            h.free(at, size, |_| ()).unwrap();
        }
        assert_eq!(h.used_bytes(), 0);
        assert_eq!(h.allocate(512 * UNIT, 1), Some(0));
    }

    #[test]
    fn impossible_requests_are_refused() {
        let h = Heap::<8>::new();
        assert_eq!(h.allocate(8 * UNIT + 1, 1), None);
        assert_eq!(h.allocate(usize::MAX, 1), None);
        assert_eq!(h.allocate(1, 8192), None);
        assert_eq!(h.allocate(8 * UNIT, 1), Some(0));
        assert_eq!(h.allocate(1, 1), None);
    }

    #[test]
    fn bad_frees_are_rejected_without_touching_memory() {
        let h = Heap::<16>::new();
        let a = h.allocate(100, 1).unwrap(); // 4 units
        let b = h.allocate(UNIT, 1).unwrap();
        let no_wipe = |_| panic!("wiped memory it should not have");
        for (at, size) in [
            (a + 1, 100),   // not where it starts
            (a + UNIT, 68), // the middle
            (a, 10),        // too short
            (a, 200),       // too long, reaching into b
            (9 * UNIT, 10), // never allocated
            (1 << 40, 10),  // outside
            (a, usize::MAX),
        ] {
            assert_eq!(h.free(at, size, no_wipe), Err(BadFree), "{at} {size}");
        }
        h.free(a, 100, |n| assert_eq!(n, 4 * UNIT)).unwrap();
        assert_eq!(h.free(a, 100, no_wipe), Err(BadFree), "double free");
        h.free(b, UNIT, |_| ()).unwrap();
    }
}
