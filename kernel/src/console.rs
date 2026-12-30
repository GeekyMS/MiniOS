//! `println!` for the kernel, over the serial port, and on a PC also on
//! the screen (D112).
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering};

use crate::board::uart;

/// Set while a thread is printing, so that lines do not get mixed up.
static BUSY: AtomicBool = AtomicBool::new(false);

struct Serial;

impl Write for Serial {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for byte in s.bytes() {
            if byte == b'\n' {
                uart::send(b'\r');
            }
            uart::send(byte);
            #[cfg(target_arch = "x86_64")]
            crate::board::screen::show(byte);
        }
        Ok(())
    }
}

// WHY: the port is slow, so others may run while a line goes out. Pausing
// interrupts instead would lose typed input.
pub fn print(args: fmt::Arguments) {
    // WHY: the idle loop gets the processor back only when no thread wants
    // it. Holding the line while threads wait for it would stop them all.
    #[cfg(threads)]
    if crate::threads::idle_is_running() {
        print_now(args);
        return;
    }
    while BUSY.swap(true, Ordering::Acquire) {
        #[cfg(threads)]
        crate::threads::give_way();
    }
    print_now(args);
    BUSY.store(false, Ordering::Release);
}

/// Prints without waiting for anyone. For crash reports.
pub fn print_now(args: fmt::Arguments) {
    let _ = Serial.write_fmt(args);
}

macro_rules! println {
    () => {
        $crate::console::print(format_args!("\n"))
    };
    ($($arg:tt)*) => {
        $crate::console::print(format_args!("{}\n", format_args!($($arg)*)))
    };
}
pub(crate) use println;
