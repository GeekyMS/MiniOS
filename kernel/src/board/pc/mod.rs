//! A PC (D39, D110). Part of `board` (D47).
use super::mmio;
use crate::arch::lock::Lock;
use crate::handover::Handover;

pub mod ahci;
pub mod clock;
#[cfg(feature = "test-programs")]
pub mod dma_attack;
pub mod interrupts;
pub mod keyboard;
mod pci;
mod port;
pub mod rng;
pub mod screen;
pub mod storage;
pub mod uart;
mod vtd;

pub const NAME: &str = "PC";

/// Every page with a device the kernel uses: the two interrupt
/// controllers. The rest of the PC's devices are out of reach even for the
/// kernel (D38). The serial port and the old chips use ports instead.
pub const DEVICE_PAGES: &[usize] = &[interrupts::DEVICES, interrupts::LOCAL];

/// The kernel uses at most the first 512 MB, as on the Pi.
pub const RAM_END: usize = 512 << 20;

/// The loader puts the kernel at 1 MB, and `pc.ld` makes sure it ends
/// before this.
pub const IMAGE_LIMIT: usize = 8 << 20;

/// What the loader said, kept until the kernel is done starting.
static HANDOVER: Lock<Option<Handover>> = Lock::new(None);

/// Called once, at entry, with the loader's handover.
pub fn receive_handover(handover: Handover) {
    HANDOVER.with(|h| *h = Some(handover));
}

/// Whether the loader's handover makes sense.
pub fn check_handover() -> Result<(), &'static str> {
    HANDOVER.with(|h| match h {
        Some(h) => h.check().map(|_| ()),
        None => Err("the loader said nothing"),
    })
}

/// Takes over the screen the loader described (D112).
pub fn start_screen() -> Result<(usize, usize), &'static str> {
    let screen = HANDOVER.with(|h| h.as_ref().map(|h| h.screen));
    screen::init(screen.ok_or("the loader said nothing")?)
}

/// Shows `each` the memory that is there and free, as the firmware told
/// the loader. The kernel image is not part of it.
pub fn usable_memory(each: &mut dyn FnMut(usize, usize)) {
    HANDOVER.with(|h| {
        if let Some(Ok(ranges)) = h.as_ref().map(Handover::check) {
            for &[start, end] in ranges {
                each(start as usize, end as usize);
            }
        }
    });
}
