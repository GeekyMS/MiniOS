//! Physical memory, handed out in 4 KB frames.
use core::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

pub const FRAME_SIZE: usize = 4096;

// WHY: `RESERVED` is 0, so a frame nobody has declared usable is never
// handed out.
const RESERVED: u8 = 0;
/// Free, but may hold data from before boot.
const FREE_DIRTY: u8 = 1;
const FREE_WIPED: u8 = 2;
const USED: u8 = 3;

/// One frame of memory. Whoever holds this is its only owner: it cannot be
/// copied, and only `Frames` can make one.
#[derive(Debug, PartialEq, Eq)]
pub struct Frame(usize);

impl Frame {
    /// A handle to a frame someone else owns. Only for tests that check
    /// what is in a frame after it was given back.
    #[cfg(any(feature = "test-programs", feature = "test-shell"))]
    pub fn forge(address: usize) -> Self {
        Self(address / FRAME_SIZE)
    }

    /// Its physical address.
    pub fn address(&self) -> usize {
        self.0 * FRAME_SIZE
    }
}

/// Keeps track of `N` frames, starting at physical address 0.
pub struct Frames<const N: usize> {
    state: [AtomicU8; N],
    free: AtomicUsize,
    /// Where to start looking.
    next: AtomicUsize,
}

impl<const N: usize> Frames<N> {
    pub const fn new() -> Self {
        Self {
            state: [const { AtomicU8::new(RESERVED) }; N],
            free: AtomicUsize::new(0),
            next: AtomicUsize::new(0),
        }
    }

    /// Declares the whole frames between two addresses usable. Meant for
    /// boot; frames already in use are left alone.
    pub fn add(&self, start: usize, end: usize) {
        let first = start.div_ceil(FRAME_SIZE);
        let last = (end / FRAME_SIZE).min(N);
        for state in self.state.get(first..last).unwrap_or_default() {
            if state.load(Ordering::Relaxed) == RESERVED {
                state.store(FREE_DIRTY, Ordering::Relaxed);
                self.free.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// A frame full of zeros, or `None` when there is no memory left.
    pub fn allocate(&self, wipe: impl FnOnce(&mut Frame)) -> Option<Frame> {
        let next = self.next.load(Ordering::Relaxed);
        for index in (next..N).chain(0..next) {
            let state = self.state.get(index)?;
            let was = state.load(Ordering::Relaxed);
            if was != FREE_DIRTY && was != FREE_WIPED {
                continue;
            }
            // Fails only if someone else took it in the meantime.
            if state
                .compare_exchange(was, USED, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
            {
                continue;
            }
            self.free.fetch_sub(1, Ordering::Relaxed);
            self.next.store(index + 1, Ordering::Relaxed);
            let mut frame = Frame(index);
            if was == FREE_DIRTY {
                wipe(&mut frame);
            }
            return Some(frame);
        }
        None
    }

    /// Wipes a frame and makes it available again.
    pub fn free(&self, mut frame: Frame, wipe: impl FnOnce(&mut Frame)) {
        wipe(&mut frame);
        if let Some(state) = self.state.get(frame.0) {
            state.store(FREE_WIPED, Ordering::Release);
            self.free.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn free_bytes(&self) -> usize {
        self.free.load(Ordering::Relaxed) * FRAME_SIZE
    }

    /// The addresses of the frames in use right now.
    #[cfg(feature = "test-shell")]
    pub fn used(&self) -> impl Iterator<Item = usize> + '_ {
        self.state
            .iter()
            .enumerate()
            .filter(|(_, s)| s.load(Ordering::Relaxed) == USED)
            .map(|(i, _)| i * FRAME_SIZE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_WIPE: fn(&mut Frame) = |f| panic!("{f:?} wiped again");

    #[test]
    fn nothing_is_usable_until_declared() {
        let f = Frames::<8>::new();
        assert_eq!(f.allocate(|_| ()), None);
        assert_eq!(f.free_bytes(), 0);
    }

    #[test]
    fn only_whole_frames_inside_the_range_are_used() {
        let f = Frames::<8>::new();
        f.add(1, 4 * FRAME_SIZE - 1); // frames 1 and 2
        f.add(FRAME_SIZE, 2 * FRAME_SIZE); // again: changes nothing
        assert_eq!(f.free_bytes(), 2 * FRAME_SIZE);
        let got: Vec<usize> = std::iter::from_fn(|| f.allocate(|_| ()))
            .map(|x| x.address())
            .collect();
        assert_eq!(got, [FRAME_SIZE, 2 * FRAME_SIZE]);
        f.add(6 * FRAME_SIZE, usize::MAX); // clipped to what exists
        assert_eq!(f.free_bytes(), 2 * FRAME_SIZE);
    }

    #[test]
    fn running_out_is_refused_and_freeing_recovers() {
        let f = Frames::<4>::new();
        f.add(0, 4 * FRAME_SIZE);
        let mut held: Vec<Frame> = std::iter::from_fn(|| f.allocate(|_| ())).collect();
        assert_eq!(held.len(), 4);
        assert_eq!(f.allocate(|_| ()), None);
        let back = held.remove(2);
        let address = back.address();
        f.free(back, |_| ());
        assert_eq!(f.allocate(|_| ()).unwrap().address(), address);
        assert_eq!(f.allocate(|_| ()), None);
    }

    #[test]
    fn memory_is_wiped_before_first_use_and_on_every_free() {
        let f = Frames::<1>::new();
        f.add(0, FRAME_SIZE);
        let mut wiped = 0;
        let frame = f.allocate(|_| wiped += 1).unwrap();
        assert_eq!(wiped, 1);
        f.free(frame, |_| wiped += 1);
        assert_eq!(wiped, 2);
        // Already clean, so handing it out again needs no work.
        f.allocate(NO_WIPE).unwrap();
    }
}
