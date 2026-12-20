//! What to do when hardware interrupts the kernel.
use crate::arch::{self, timer};
use crate::board::interrupts as controller;
use crate::board::uart::{self, Received};
use crate::ring::Ring;
use crate::threads;

/// Typed input waiting to be read. The interrupt handler fills it and the
/// kernel's main loop empties it.
pub static INPUT: Ring<256> = Ring::new();

pub fn start() -> Result<(), &'static str> {
    controller::init();
    timer::start()?;
    uart::enable_input();
    arch::enable_interrupts();
    Ok(())
}

/// Runs with interrupts masked, so it is never interrupted itself.
pub fn handle() {
    let pending = controller::pending();
    if pending.timer {
        timer::on_interrupt();
    }
    if pending.serial {
        uart::receive(|r| match r {
            Received::Byte(b) => INPUT.push(b),
            Received::Bad => INPUT.count_lost(),
            Received::AfterLoss(b) => {
                INPUT.count_lost();
                INPUT.push(b);
            }
        });
    }
    // Only those two are switched on. Anything else is a bug, and ignoring
    // it would bring it straight back, forever.
    if pending.unknown {
        panic!("interrupt from an unknown device");
    }
    // Last, because this may continue another thread.
    if pending.timer {
        threads::on_tick();
    }
}
