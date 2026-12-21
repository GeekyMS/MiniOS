//! The processor's own timer, interrupting at a fixed rate.
use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering};

/// How often the kernel is interrupted (D51).
pub const TICK_MS: u64 = 10;

// WHY: only `start` and the interrupt handler write these, and never at the
// same time, so plain loads and stores are enough.
static TICKS: AtomicU64 = AtomicU64::new(0);
static INTERVAL: AtomicU64 = AtomicU64::new(0);
static DEADLINE: AtomicU64 = AtomicU64::new(0);

super::read_register!(frequency, "cntfrq_el0");

fn counter() -> u64 {
    let value: u64;
    // SAFETY: reads a free-running counter. The `isb` keeps it from being
    // read early.
    unsafe { asm!("isb", "mrs {}, cntpct_el0", out(reg) value, options(nomem, nostack)) };
    value
}

fn set_deadline(at: u64) {
    DEADLINE.store(at, Ordering::Relaxed);
    // SAFETY: only decides when the next timer interrupt happens.
    unsafe { asm!("msr cntp_cval_el0, {}", "isb", in(reg) at, options(nomem, nostack)) };
}

pub fn start() -> Result<(), &'static str> {
    // The firmware sets the frequency, so it is not trusted to make sense.
    let interval = frequency() / 1000 * TICK_MS;
    if interval == 0 {
        return Err("the timer frequency is not set");
    }
    INTERVAL.store(interval, Ordering::Relaxed);
    set_deadline(counter().wrapping_add(interval));
    // SAFETY: turns the timer on. Its interrupt is handled below.
    unsafe { asm!("msr cntp_ctl_el0, {}", "isb", in(reg) 1u64, options(nomem, nostack)) };
    Ok(())
}

/// Counts every tick that has passed, even if the kernel was held up and
/// missed some, so the clock never falls behind.
pub fn on_interrupt() {
    let interval = INTERVAL.load(Ordering::Relaxed);
    let deadline = DEADLINE.load(Ordering::Relaxed);
    let Some(late) = counter().checked_sub(deadline) else {
        return;
    };
    let passed = late.checked_div(interval).unwrap_or(0) + 1;
    TICKS.store(
        TICKS.load(Ordering::Relaxed).wrapping_add(passed),
        Ordering::Relaxed,
    );
    set_deadline(deadline.wrapping_add(passed.wrapping_mul(interval)));
}

#[cfg_attr(
    any(feature = "test-threads", feature = "test-programs"),
    allow(dead_code)
)]
/// Time since `start`, in steps of `TICK_MS`.
pub fn uptime_ms() -> u64 {
    TICKS.load(Ordering::Relaxed).saturating_mul(TICK_MS)
}

/// Time since the processor started, in microseconds.
pub fn now_us() -> u64 {
    let (now, per_second) = (counter(), frequency().max(1));
    // Split, so that the multiplication cannot overflow.
    (now / per_second) * 1_000_000 + (now % per_second) * 1_000_000 / per_second
}
