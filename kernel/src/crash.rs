//! Crash reports. Every crash stops the machine for good (D48).
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, Ordering};

use crate::arch::Fault;
use crate::console::print_now;
use crate::{arch, board};

macro_rules! println {
    ($($arg:tt)*) => {
        print_now(format_args!("{}\n", format_args!($($arg)*)))
    };
}

/// Release builds say only what kind of crash it was (D52).
const DETAILED: bool = cfg!(debug_assertions) && !cfg!(feature = "test-release-report");

static CRASHED: AtomicBool = AtomicBool::new(false);

fn report(body: impl FnOnce()) -> ! {
    // Report once only: a crash inside the report itself just stops.
    // WHY: separate load and store, not `swap`. Swap needs exclusive access
    // instructions, which are not reliable if the memory setup is what broke.
    if !CRASHED.load(Ordering::Relaxed) {
        CRASHED.store(true, Ordering::Relaxed);
        body();
        println!("stopped");
        board::uart::flush();
    }
    arch::halt()
}

#[panic_handler]
fn on_panic(info: &PanicInfo) -> ! {
    report(|| {
        if DETAILED {
            println!("\nKERNEL PANIC: {info}");
        } else {
            println!("\nKERNEL PANIC");
        }
    })
}

/// The processor refused to do something the kernel asked of it.
pub fn on_fault(fault: &Fault) -> ! {
    report(|| {
        println!("\nKERNEL FAULT: {}", fault.kind());
        if DETAILED {
            fault.details(&mut |name, value| println!("  {name:<9} {value:#018x}"));
        }
    })
}
