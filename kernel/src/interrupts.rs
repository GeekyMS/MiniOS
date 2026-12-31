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
    // A PC without a PS/2 keyboard still works over the serial line.
    #[cfg(target_arch = "x86_64")]
    if let Err(why) = crate::board::keyboard::init() {
        crate::console::println!("keyboard: not used: {why}");
    }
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
        arrived |= take_serial();
        #[cfg(target_arch = "x86_64")]
        flood::interrupted(controller::Line::Serial);
    }
    // The PC's keyboard goes into the same input as the serial line: one
    // shell reads both (D122). With no room left, the controller keeps the
    // next key until `make_room`.
    #[cfg(target_arch = "x86_64")]
    if pending.keyboard {
        arrived |= take_keys();
        flood::interrupted(controller::Line::Keyboard);
    }
    #[cfg(target_arch = "x86_64")]
    if pending.timer {
        arrived |= flood::poll();
    }
    // Only those are switched on. Anything else is a bug, and ignoring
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

/// Moves bytes from the serial port into the input. Says whether any
/// arrived.
fn take_serial() -> bool {
    let mut arrived = false;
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
    arrived
}

/// The PC's two input lines, handled the hybrid way (D132): interrupts
/// while input comes at a normal pace, so it is taken at once and none is
/// lost; polled on each timer tick while a line floods, so a flood costs
/// at most one poll per tick.
#[cfg(target_arch = "x86_64")]
mod flood {
    use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use crate::board::interrupts::{self as controller, Line};

    /// Interrupts from one line in one tick (10 ms) before it counts as a
    /// flood. Typing or pasting stays far below; at the serial port's
    /// fastest, one interrupt per byte would be about 115 per tick.
    const BUDGET: u32 = 64;

    static COUNT: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
    static POLLED: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
    /// How many times a line was switched to polling.
    pub static FLOODS: AtomicU32 = AtomicU32::new(0);

    fn take(line: Line) -> bool {
        match line {
            Line::Serial => super::take_serial(),
            Line::Keyboard => super::take_keys(),
        }
    }

    /// Called after each interrupt from `line`.
    pub fn interrupted(line: Line) {
        let n = line as usize;
        if COUNT[n].fetch_add(1, Ordering::Relaxed) + 1 > BUDGET
            && !POLLED[n].swap(true, Ordering::Relaxed)
        {
            controller::hold_line(line);
            FLOODS.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Called on each tick: polls flooding lines, and switches a line back
    /// on once a poll finds it quiet. Says whether input arrived.
    pub fn poll() -> bool {
        let mut arrived = false;
        for line in [Line::Serial, Line::Keyboard] {
            let n = line as usize;
            COUNT[n].store(0, Ordering::Relaxed);
            if !POLLED[n].load(Ordering::Relaxed) {
                continue;
            }
            if take(line) {
                arrived = true;
                continue;
            }
            controller::release_line(line);
            POLLED[n].store(false, Ordering::Relaxed);
            // WHY: the line signals a change, not a level. A byte that came
            // just before it was switched back on would bring no interrupt
            // and sit there for ever: take it now, which also re-arms it.
            if take(line) {
                arrived = true;
                interrupted(line);
            }
        }
        arrived
    }
}

/// How many times an input line flooded and was switched to polling.
#[cfg(all(target_arch = "x86_64", feature = "test-shell"))]
pub fn floods() -> u32 {
    flood::FLOODS.load(core::sync::atomic::Ordering::Relaxed)
}

/// Moves typed keys from the PC's keyboard into the input. Says whether
/// any arrived.
#[cfg(target_arch = "x86_64")]
fn take_keys() -> bool {
    let mut arrived = false;
    crate::board::keyboard::receive(INPUT.room(), |b| {
        INPUT.push(b);
        arrived = true;
    });
    if INPUT.room() == 0 {
        HELD.store(true, Ordering::Relaxed);
    }
    arrived
}

/// Called by the reader after taking bytes: lets input in again.
pub fn make_room() {
    without_interrupts(|| {
        if HELD.swap(false, Ordering::Relaxed) {
            uart::resume_input();
            // Keys the keyboard kept while there was no room.
            #[cfg(target_arch = "x86_64")]
            if take_keys() {
                crate::keyboard::wake_reader();
            }
        }
    });
}
