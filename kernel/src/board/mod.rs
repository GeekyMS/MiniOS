//! Board-specific code: addresses and devices. One of the two places where
//! `unsafe` is allowed (D47).
#[cfg(not(feature = "pi4"))]
pub mod interrupts;
pub mod uart;

#[cfg(not(feature = "pi4"))]
mod chosen {
    pub const NAME: &str = "Raspberry Pi 3";
    /// Cortex-A53.
    pub const CPU_PART: u64 = 0xd03;
    pub const PERIPHERALS: usize = 0x3f00_0000;
}

#[cfg(feature = "pi4")]
mod chosen {
    pub const NAME: &str = "Raspberry Pi 4";
    /// Cortex-A72.
    pub const CPU_PART: u64 = 0xd08;
    pub const PERIPHERALS: usize = 0xfe00_0000;
}

pub use chosen::{CPU_PART, NAME};
