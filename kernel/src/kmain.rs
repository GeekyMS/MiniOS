//! The kernel's entry point once the processor is set up.
use crate::console::println;
use crate::{arch, board};

pub fn kernel_main() -> ! {
    // On the wrong board the serial port is not where we think it is, so
    // stop without a message rather than write to unknown hardware.
    if arch::cpu_part() != board::CPU_PART {
        arch::halt();
    }
    board::uart::init();

    println!("hello from MiniOS");
    println!(
        "board: {}, privilege level: EL{}",
        board::NAME,
        arch::current_el()
    );

    #[cfg(feature = "test-selfcheck")]
    crate::selfcheck::run();
    #[cfg(feature = "test-panic")]
    panic!("deliberate test crash");
    #[cfg(feature = "test-cores")]
    arch::wake_other_cores();
    #[cfg(feature = "test-fault")]
    {
        arch::use_floating_point();
        println!("floating point was NOT stopped");
    }

    #[allow(unreachable_code)]
    {
        println!("nothing left to do, stopping");
        board::uart::flush();
        arch::halt()
    }
}
