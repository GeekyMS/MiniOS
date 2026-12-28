//! A fixed-size byte buffer between one writer (the interrupt handler) and
//! one reader (the main loop). When full, new bytes are dropped (D53).
use core::sync::atomic::{AtomicU8, AtomicU32, AtomicUsize, Ordering};

pub struct Ring<const N: usize> {
    bytes: [AtomicU8; N],
    /// How many bytes were ever read and written. Their difference is how
    /// many are waiting.
    // WHY: each counter has a single writer, so plain loads and stores are
    // enough. That keeps the interrupt handler from ever having to retry.
    read: AtomicUsize,
    written: AtomicUsize,
    lost: AtomicU32,
}

impl<const N: usize> Ring<N> {
    const POWER_OF_TWO: () = assert!(N.is_power_of_two());

    pub const fn new() -> Self {
        // Lets the counters wrap around without losing their place.
        let () = Self::POWER_OF_TWO;
        Self {
            bytes: [const { AtomicU8::new(0) }; N],
            read: AtomicUsize::new(0),
            written: AtomicUsize::new(0),
            lost: AtomicU32::new(0),
        }
    }

    /// Writer only.
    pub fn push(&self, byte: u8) {
        let written = self.written.load(Ordering::Relaxed);
        let waiting = written.wrapping_sub(self.read.load(Ordering::Acquire));
        match self.bytes.get(written % N) {
            Some(slot) if waiting < N => {
                slot.store(byte, Ordering::Relaxed);
                self.written
                    .store(written.wrapping_add(1), Ordering::Release);
            }
            _ => self.count_lost(),
        }
    }

    /// How many more bytes fit. Writer only: the reader can only make it
    /// larger meanwhile.
    pub fn room(&self) -> usize {
        let written = self.written.load(Ordering::Relaxed);
        N.saturating_sub(written.wrapping_sub(self.read.load(Ordering::Acquire)))
    }

    /// Writer only.
    pub fn count_lost(&self) {
        let lost = self.lost.load(Ordering::Relaxed);
        self.lost.store(lost.wrapping_add(1), Ordering::Relaxed);
    }

    /// Reader only.
    pub fn pop(&self) -> Option<u8> {
        let read = self.read.load(Ordering::Relaxed);
        if read == self.written.load(Ordering::Acquire) {
            return None;
        }
        let slot = self.bytes.get(read % N)?;
        let byte = slot.load(Ordering::Relaxed);
        // Typed input may be a password: do not leave it lying around.
        slot.store(0, Ordering::Relaxed);
        self.read.store(read.wrapping_add(1), Ordering::Release);
        Some(byte)
    }

    /// How many bytes have been dropped so far. Wraps around.
    pub fn lost(&self) -> u32 {
        self.lost.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain<const N: usize>(r: &Ring<N>) -> Vec<u8> {
        std::iter::from_fn(|| r.pop()).collect()
    }

    #[test]
    fn bytes_come_out_in_order() {
        let r = Ring::<4>::new();
        assert_eq!(r.pop(), None);
        for round in 0..10 {
            r.push(round);
            r.push(round + 100);
            assert_eq!(drain(&r), [round, round + 100]);
        }
        assert_eq!(r.lost(), 0);
    }

    #[test]
    fn a_full_buffer_drops_and_counts_new_bytes_and_keeps_the_old() {
        let r = Ring::<4>::new();
        for b in 0..100 {
            r.push(b);
        }
        assert_eq!(drain(&r), [0, 1, 2, 3]);
        assert_eq!(r.lost(), 96);
        r.push(7);
        assert_eq!(drain(&r), [7]);
    }

    #[test]
    fn counters_may_wrap_around() {
        let r = Ring::<4>::new();
        r.read.store(usize::MAX - 1, Ordering::Relaxed);
        r.written.store(usize::MAX - 1, Ordering::Relaxed);
        for b in 1..=5 {
            r.push(b);
        }
        assert_eq!(drain(&r), [1, 2, 3, 4]);
        assert_eq!(r.lost(), 1);
    }

    #[test]
    fn room_shrinks_as_it_fills_and_grows_as_it_is_read() {
        let r = Ring::<4>::new();
        assert_eq!(r.room(), 4);
        for b in 0..4 {
            r.push(b);
        }
        assert_eq!(r.room(), 0);
        r.pop();
        assert_eq!(r.room(), 1);
    }

    #[test]
    fn read_bytes_are_wiped() {
        let r = Ring::<4>::new();
        r.push(b'x');
        r.pop();
        assert!(r.bytes.iter().all(|b| b.load(Ordering::Relaxed) == 0));
    }
}
