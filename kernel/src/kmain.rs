//! The kernel's entry point once the processor is set up.
use crate::console::println;
use crate::{arch, board};

pub fn kernel_main() -> ! {
    // On the wrong board the serial port is not where we think it is, so
    // stop without a message rather than write to unknown hardware.
    if arch::cpu_part() != board::CPU_PART {
        arch::halt();
    }
    // Before this works there is no way to say what went wrong.
    if arch::memory::init().is_err() {
        arch::halt();
    }
    board::uart::init();
    arch::enable_fault_reports();

    println!("hello from MiniOS");
    println!(
        "board: {}, privilege level: EL{}",
        board::NAME,
        arch::current_el()
    );

    if let Err(why) = arch::memory::audit() {
        panic!("memory rules: {why}");
    }
    println!(
        "memory: {} MB free, kernel heap {} bytes used",
        arch::memory::free_bytes() >> 20,
        arch::memory::heap_used_bytes()
    );

    #[cfg(feature = "qemu-test")]
    crate::sabotage::run();
    run()
}

/// Starts the threads and lets them have the processor.
#[cfg(not(feature = "pi4"))]
fn run() -> ! {
    if let Err(why) = crate::threads::start() {
        panic!("cannot start threads: {why}");
    }
    if let Err(why) = crate::interrupts::start() {
        panic!("cannot start interrupts: {why}");
    }
    #[cfg(feature = "test-registers")]
    arch::qemu::exit(u64::from(!arch::sabotage::registers_survive_interrupts()));
    #[cfg(feature = "test-threads")]
    crate::threadcheck::start();
    #[cfg(not(feature = "test-threads"))]
    crate::demo::start();
    crate::threads::idle()
}

#[cfg(feature = "pi4")]
fn run() -> ! {
    println!("no interrupts on this board yet, stopping");
    board::uart::flush();
    arch::halt()
}
