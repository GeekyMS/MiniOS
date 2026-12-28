//! What to do when hardware interrupts the kernel.
use core::sync::atomic::{AtomicBool, Ordering};

use crate::arch::lock::without_interrupts;
use crate::arch::{self, timer};
use crate::board::interrupts as controller;
use crate::board::uart::{self, Received};
use crate::ring::Ring;
use crate::threads;

/// Typed input waiting to be read. The interrupt handler fills it and the
/// keyboard ticket's holder empties it.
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
    let mut arrived = false;
    if pending.serial {
        uart::receive(INPUT.room(), |r| match r {
            Received::Byte(b) => {
                INPUT.push(b);
                arrived = true;
            }
            Received::Bad => INPUT.count_lost(),
            Received::AfterLoss(b) => {
                INPUT.count_lost();
                INPUT.push(b);
                arrived = true;
            }
        });
        // WHY: a full buffer would bring the interrupt straight back for
        // every byte, and a flood would leave no time for anything else.
        // Held, the input waits in the port until the reader makes room.
        if INPUT.room() == 0 {
            HELD.store(true, Ordering::Relaxed);
            uart::hold_input();
        }
    }
    // Only those two are switched on. Anything else is a bug, and ignoring
    // it would bring it straight back, forever.
    if pending.unknown {
        panic!("interrupt from an unknown device");
    }
    if arrived {
        crate::keyboard::wake_reader();
    }
    // Last, because this may continue another thread.
    if pending.timer {
        threads::on_tick();
    } else if arrived {
        threads::switch_if_needed();
    }
}

/// Whether input is held because the buffer was full.
static HELD: AtomicBool = AtomicBool::new(false);

/// Called by the reader after taking bytes: lets input in again.
pub fn make_room() {
    without_interrupts(|| {
        if HELD.swap(false, Ordering::Relaxed) {
            uart::resume_input();
        }
    });
}
