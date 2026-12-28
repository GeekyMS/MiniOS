//! The old timer chip (8254), whose speed is fixed, and the local interrupt
//! controller's timer, measured against it.
use super::interrupts::{LOCAL, TIMER};
use super::mmio::Register;
use super::port;

const TIMER_SETUP: Register = Register::at(LOCAL + 0x320);
const START_COUNT: Register = Register::at(LOCAL + 0x380);
const COUNT_NOW: Register = Register::at(LOCAL + 0x390);
const DIVIDE: Register = Register::at(LOCAL + 0x3e0);
const DIVIDE_BY_16: u32 = 0b0011;
const MASKED: u32 = 1 << 16;
const REPEAT: u32 = 1 << 17;

const CHIP_HZ: u64 = 1_193_182;
const MEASURE_MS: u64 = 50;

pub struct Measured {
    /// Of the counter passed to `measure`.
    pub counter_per_ms: u64,
    pub timer_per_ms: u64,
}

/// Lets the old chip count 50 ms and sees how far `counter` and the local
/// timer got meanwhile.
pub fn measure(counter: impl Fn() -> u64) -> Result<Measured, &'static str> {
    TIMER_SETUP.write(MASKED);
    DIVIDE.write(DIVIDE_BY_16);
    START_COUNT.write(u32::MAX);
    // Channel 2, which only counts: gate on, speaker off, count once.
    let speaker = port::read(0x61);
    port::write(0x61, (speaker & !0x02) | 0x01);
    let count = CHIP_HZ * MEASURE_MS / 1000;
    port::write(0x43, 0b1011_0000);
    port::write(0x42, count as u8);
    port::write(0x42, (count >> 8) as u8);
    let (counter_before, timer_before) = (counter(), COUNT_NOW.read());
    let done = (0..100_000_000).any(|_| port::read(0x61) & 0x20 != 0);
    let (counter_after, timer_after) = (counter(), COUNT_NOW.read());
    START_COUNT.write(0);
    port::write(0x61, speaker);
    if !done {
        return Err("the PC's timer chip does not count");
    }
    Ok(Measured {
        counter_per_ms: counter_after.saturating_sub(counter_before) / MEASURE_MS,
        timer_per_ms: u64::from(timer_before.saturating_sub(timer_after)) / MEASURE_MS,
    })
}

/// Interrupts every `per_tick` counts of the local timer.
pub fn start_ticks(per_tick: u32) {
    DIVIDE.write(DIVIDE_BY_16);
    TIMER_SETUP.write(TIMER as u32 | REPEAT);
    START_COUNT.write(per_tick);
}
