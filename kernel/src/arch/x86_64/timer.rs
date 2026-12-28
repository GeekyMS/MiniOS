//! Time on a PC: the processor's cycle counter for the clock, and the
//! local interrupt controller's timer for the tick. Both run at speeds the
//! PC does not tell us, so they are measured against the old timer chip,
//! whose speed is fixed.
use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering};

use crate::board::clock;

/// How often the kernel is interrupted (D51).
pub const TICK_MS: u64 = 10;

/// Cycle counts per millisecond, 0 until `start`.
static PER_MS: AtomicU64 = AtomicU64::new(0);
static STARTED: AtomicU64 = AtomicU64::new(0);
static TICKS: AtomicU64 = AtomicU64::new(0);

fn counter() -> u64 {
    let (low, high): (u32, u32);
    // SAFETY: reads the cycle counter. `lfence` keeps it from being read
    // early.
    unsafe {
        asm!("lfence", "rdtsc", out("eax") low, out("edx") high,
             options(nomem, nostack, preserves_flags));
    }
    (u64::from(high) << 32) | u64::from(low)
}

pub fn start() -> Result<(), &'static str> {
    let measured = clock::measure(counter)?;
    let per_tick = measured
        .timer_per_ms
        .checked_mul(TICK_MS)
        .and_then(|t| u32::try_from(t).ok())
        .filter(|&t| t > 0)
        .ok_or("the interrupt controller's timer runs at a speed MiniOS cannot use")?;
    if measured.counter_per_ms < 1000 {
        return Err("the cycle counter is too slow to keep time");
    }
    PER_MS.store(measured.counter_per_ms, Ordering::Relaxed);
    STARTED.store(counter(), Ordering::Relaxed);
    clock::start_ticks(per_tick);
    Ok(())
}

/// Counts the ticks from the clock, not from the interrupts, so the count
/// never falls behind when the kernel was held up.
pub fn on_interrupt() {
    let per_tick = PER_MS
        .load(Ordering::Relaxed)
        .saturating_mul(TICK_MS)
        .max(1);
    let since = counter().saturating_sub(STARTED.load(Ordering::Relaxed));
    TICKS.store(since / per_tick, Ordering::Relaxed);
}

#[cfg_attr(
    any(feature = "test-threads", feature = "test-programs"),
    allow(dead_code)
)]
/// Time since `start`, in steps of `TICK_MS`.
pub fn uptime_ms() -> u64 {
    TICKS.load(Ordering::Relaxed).saturating_mul(TICK_MS)
}

/// Time since the processor started, in microseconds. 0 until `start`.
pub fn now_us() -> u64 {
    let (now, per_ms) = (counter(), PER_MS.load(Ordering::Relaxed));
    if per_ms == 0 {
        return 0;
    }
    // Split, so that the multiplication cannot overflow.
    (now / per_ms) * 1000 + (now % per_ms) * 1000 / per_ms
}
