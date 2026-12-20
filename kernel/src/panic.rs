//! A crash prints what happened and stops the machine for good (D48).
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, Ordering};

use crate::console::println;
use crate::{arch, board};

static PANICKING: AtomicBool = AtomicBool::new(false);

#[panic_handler]
fn on_panic(info: &PanicInfo) -> ! {
    // WHY: separate load and store, not `swap`. Swap needs exclusive access
    // instructions, which are not reliable while the MMU is off.
    if !PANICKING.load(Ordering::Relaxed) {
        PANICKING.store(true, Ordering::Relaxed);
        println!("\nKERNEL PANIC: {info}");
        println!("stopped");
        board::uart::flush();
    }
    arch::halt()
}
