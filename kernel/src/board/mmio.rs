//! Reading and writing device registers.
// Necessary: devices only listen to exact reads and writes at their
// addresses, which Rust cannot check.
use core::ptr::{read_volatile, write_volatile};

use crate::paging::KERNEL_BASE;

/// A device register. Only this board's own code can name one, so the
/// addresses are all in `board`.
#[derive(Clone, Copy)]
pub(super) struct Register(usize);

impl Register {
    /// `physical` must be a register in one of `board::DEVICE_PAGES`, or a
    /// pixel of a PC's screen.
    pub(super) const fn at(physical: usize) -> Self {
        assert!(physical.is_multiple_of(4));
        Self(KERNEL_BASE + physical)
    }

    pub(super) fn read(self) -> u32 {
        // SAFETY: aligned, and either a mapped device register or, if
        // `board` got it wrong, unmapped, which faults cleanly.
        unsafe { read_volatile(self.0 as *const u32) }
    }

    pub(super) fn write(self, value: u32) {
        // SAFETY: as in `read`. No register this board uses can start DMA or
        // otherwise change memory: the SD controller's DMA is never turned
        // on, and its DMA addresses are never named (`emmc`, D84).
        unsafe { write_volatile(self.0 as *mut u32, value) }
    }
}
