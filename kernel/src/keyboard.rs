//! Typed input, for the holder of the keyboard ticket only (D94). The
//! interrupt handler fills `INPUT`; this is its one reader.
use minios_core::process::ProcId;

use crate::arch::lock::Lock;
use crate::console::println;
use crate::interrupts::{self, INPUT};
use crate::threads;

/// How many lost bytes have been reported so far.
// WHY: the ring allows one reader at a time. The lock keeps it so even if
// two threads ever read at once.
static READER: Lock<u32> = Lock::new(0);

/// The thread waiting for keys, woken when some arrive.
static WAITING: Lock<Option<ProcId>> = Lock::new(None);

/// Marks `thread` as waiting for keys.
pub fn wait_for_keys(thread: ProcId) {
    WAITING.with(|w| *w = Some(thread));
}

/// `thread` no longer waits for keys. Leaves another waiter in place.
pub fn stop_waiting(thread: ProcId) {
    WAITING.with(|w| {
        if *w == Some(thread) {
            *w = None;
        }
    });
}

/// From the interrupt handler, when keys have arrived.
pub fn wake_reader() {
    if let Some(thread) = WAITING.with(|w| *w) {
        threads::wake_from_interrupt(thread);
    }
}

/// Takes the keys typed so far, up to `out.len()`. Never waits.
pub fn take(out: &mut [u8]) -> usize {
    let (n, lost) = READER.with(|reported| {
        let mut n = 0;
        for slot in out.iter_mut() {
            let Some(byte) = INPUT.pop() else {
                break;
            };
            *slot = byte;
            n += 1;
        }
        let now = INPUT.lost();
        let lost = now.wrapping_sub(*reported);
        *reported = now;
        (n, lost)
    });
    if n > 0 {
        interrupts::make_room();
    }
    // Outside the lock: printing may wait for the line.
    if lost != 0 {
        println!("\n[lost {lost} bytes of input]");
    }
    n
}
