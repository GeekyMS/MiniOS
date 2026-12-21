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
    #[cfg(not(feature = "pi4"))]
    {
        board::rng::init();
        println!(
            "memory: {} MB for the kernel, {} MB for programs, kernel heap {} bytes used",
            arch::memory::free_bytes() >> 20,
            arch::memory::program_free_bytes() >> 20,
            arch::memory::heap_used_bytes()
        );
    }
    #[cfg(feature = "pi4")]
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
    #[cfg(feature = "test-programs")]
    crate::programcheck::start();
    // In a thread of its own: the idle loop must not print while threads
    // run (see `console::print`).
    #[cfg(not(any(feature = "test-threads", feature = "test-programs")))]
    if let Err(why) = crate::threads::spawn("demo", 0, |_| crate::demo::start(), 0) {
        panic!("cannot start the demo: {why:?}");
    }
    crate::threads::idle()
}

#[cfg(feature = "pi4")]
fn run() -> ! {
    println!("no interrupts on this board yet, stopping");
    board::uart::flush();
    arch::halt()
}
