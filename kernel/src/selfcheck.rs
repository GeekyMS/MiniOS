//! Checks the state the start-up code promises, then leaves QEMU (test builds only).
//! Runs before interrupts are turned on.
use crate::arch;
use crate::console::println;

pub fn run() -> ! {
    let mut failed = 0;
    for (name, ok) in arch::promised_state() {
        println!("{} {name}", if ok { "ok  " } else { "FAIL" });
        failed += u64::from(!ok);
    }
    arch::qemu::exit(failed)
}
