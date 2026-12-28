//! The Raspberry Pi 3 and 4. Part of `board` (D47).
use super::mmio;

#[cfg(not(feature = "pi4"))]
pub mod emmc;
#[cfg(not(feature = "pi4"))]
pub mod interrupts;
#[cfg(not(feature = "pi4"))]
pub mod rng;
pub mod uart;

#[cfg(not(feature = "pi4"))]
mod chosen {
    pub const NAME: &str = "Raspberry Pi 3";
    /// Cortex-A53.
    pub const CPU_PART: u64 = 0xd03;
    pub const PERIPHERALS: usize = 0x3f00_0000;
    /// Every page with a device the kernel uses: interrupt controller,
    /// random numbers, pins, serial port, SD controller (D92), per-core
    /// controller.
    // The GPU mailbox shares the first page, so it is reachable. Nothing in
    // the kernel names its address.
    pub const DEVICE_PAGES: &[usize] = &[
        0x3f00_b000,
        0x3f10_4000,
        0x3f20_0000,
        0x3f20_1000,
        0x3f30_0000,
        0x4000_0000,
    ];
}

#[cfg(feature = "pi4")]
mod chosen {
    pub const NAME: &str = "Raspberry Pi 4";
    /// Cortex-A72.
    pub const CPU_PART: u64 = 0xd08;
    pub const PERIPHERALS: usize = 0xfe00_0000;
    /// Pins and serial port.
    pub const DEVICE_PAGES: &[usize] = &[0xfe20_0000, 0xfe20_1000];
}

pub use chosen::{CPU_PART, DEVICE_PAGES, NAME};

/// The kernel uses the first 512 MB. Both boards have more, but the GPU takes
/// its share from the top of the first 1 GB, and how much is only known by
/// asking its firmware.
pub const RAM_END: usize = 512 << 20;

/// The firmware loads the kernel at 0x80000, and `kernel.ld` makes sure it
/// ends before this.
pub const IMAGE_LIMIT: usize = 4 << 20;

/// Shows `each` the memory that is there and free: on the Pi, all of it
/// below `RAM_END`. The kernel image is taken out by the caller.
pub fn usable_memory(each: &mut dyn FnMut(usize, usize)) {
    each(0, RAM_END);
}
