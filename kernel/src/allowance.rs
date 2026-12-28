//! How much a program may print (D107). Each program may print a burst at
//! once, then a steady amount per second. Past that it waits; nothing is
//! dropped.

/// What may be printed at once.
pub const BURST: u64 = 8 << 10;
/// What may be printed each second after the burst: about a third of a
/// real serial port, so that several busy programs still share it.
pub const PER_SECOND: u64 = 4 << 10;

/// One program's allowance.
pub struct Allowance {
    /// When everything printed so far will have been paid for, at
    /// `PER_SECOND`, in microseconds of uptime.
    paid_at_us: u64,
}

impl Allowance {
    pub const fn new() -> Self {
        Self { paid_at_us: 0 }
    }

    /// Takes `bytes` out of the allowance at `now_us`. Answers how many
    /// microseconds to wait before printing them; 0 means at once.
    pub fn take(&mut self, now_us: u64, bytes: u64) -> u64 {
        let cost = bytes.saturating_mul(1_000_000) / PER_SECOND;
        self.paid_at_us = self.paid_at_us.max(now_us).saturating_add(cost);
        let burst = BURST * 1_000_000 / PER_SECOND;
        self.paid_at_us.saturating_sub(now_us).saturating_sub(burst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_prints_at_once() {
        let mut a = Allowance::new();
        let now = 5_000_000;
        for _ in 0..8 {
            assert_eq!(a.take(now, 1024), 0);
        }
    }

    #[test]
    fn past_the_burst_each_kilobyte_waits_a_quarter_second() {
        let mut a = Allowance::new();
        let now = 5_000_000;
        assert_eq!(a.take(now, BURST), 0);
        assert_eq!(a.take(now, 1024), 250_000);
        assert_eq!(a.take(now, 1024), 500_000);
    }

    #[test]
    fn the_allowance_refills_at_the_steady_rate_and_no_further() {
        let mut a = Allowance::new();
        assert_eq!(a.take(0, BURST), 0);
        // Half a second refills 2 KB.
        assert_eq!(a.take(500_000, 2048), 0);
        assert_eq!(a.take(500_000, 1024), 250_000);
        // A long quiet spell refills only the burst, not more.
        let later = 100_000_000;
        assert_eq!(a.take(later, BURST), 0);
        assert!(a.take(later, 1) > 0);
    }

    #[test]
    fn a_flood_prints_at_the_steady_rate() {
        // A program that prints 1 KB, waits as told, and prints again.
        let mut a = Allowance::new();
        let mut now = 0;
        let mut printed = 0;
        while now < 10_000_000 {
            now += a.take(now, 1024);
            printed += 1024;
        }
        // 10 s: the burst, then 4 KB a second.
        let most = BURST + 10 * PER_SECOND + 1024;
        assert!(printed <= most, "printed {printed}");
        assert!(printed >= most - 2048, "printed {printed}");
    }

    #[test]
    fn huge_numbers_do_not_overflow() {
        let mut a = Allowance::new();
        a.take(u64::MAX, u64::MAX);
        assert_eq!(a.take(u64::MAX, u64::MAX), 0);
    }
}
