//! The kernel's entry point once the processor is set up.
use crate::console::println;
use crate::{arch, board};

pub fn kernel_main() -> ! {
    // On the wrong board the serial port is not where we think it is, so
    // stop without a message rather than write to unknown hardware.
    #[cfg(target_arch = "aarch64")]
    if arch::cpu_part() != board::CPU_PART {
        arch::halt();
    }
    // The PC's serial port is always at the same place, so the PC can say
    // why it refuses to start (D115).
    #[cfg(target_arch = "x86_64")]
    {
        board::uart::init();
        if let Err(why) = arch::protect() {
            println!("MiniOS cannot run safely on this processor: {why}");
            board::uart::flush();
            arch::halt();
        }
        if let Err(why) = board::check_handover() {
            println!("MiniOS cannot start: {why}");
            board::uart::flush();
            arch::halt();
        }
    }
    // Before this works there is no way to say what went wrong.
    if arch::memory::init().is_err() {
        arch::halt();
    }
    #[cfg(target_arch = "aarch64")]
    board::uart::init();
    arch::enable_fault_reports();

    println!("hello from MiniOS");
    let (level, number) = arch::privilege_level();
    println!("board: {}, privilege level: {level}{number}", board::NAME);

    if let Err(why) = arch::memory::audit() {
        panic!("memory rules: {why}");
    }
    #[cfg(threads)]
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
#[cfg(threads)]
// The register test leaves QEMU before anything else starts.
#[cfg_attr(feature = "test-registers", allow(unreachable_code))]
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
    #[cfg(all(
        programs,
        not(any(feature = "test-threads", feature = "test-programs"))
    ))]
    if let Err(why) = crate::threads::spawn("demo", 0, |_| crate::demo::start(), 0) {
        panic!("cannot start the demo: {why:?}");
    }
    #[cfg(all(
        not(programs),
        not(any(feature = "test-threads", feature = "test-registers"))
    ))]
    if let Err(why) = crate::threads::spawn("echo", 0, |_| echo(), 0) {
        panic!("cannot start the echo: {why:?}");
    }
    crate::threads::idle()
}

/// Until programs run on the PC (B9b): shows that time, threads and typed
/// input work by sending typed keys back.
#[cfg(all(
    threads,
    not(programs),
    not(any(feature = "test-threads", feature = "test-registers"))
))]
fn echo() {
    use crate::{keyboard, threads};
    #[cfg(any(feature = "test-thread-panic", feature = "test-thread-overflow"))]
    crate::sabotage::broken();
    let Some(me) = threads::current() else {
        return;
    };
    println!("no programs on this machine yet (B9b); typed keys come back");
    let mut keys = [0u8; 32];
    loop {
        keyboard::wait_for_keys(me);
        let n = keyboard::take(&mut keys);
        if n == 0 {
            threads::pause(threads::FOREVER);
            continue;
        }
        keyboard::stop_waiting(me);
        for &key in keys.iter().take(n) {
            match key {
                b'\r' | b'\n' => println!(),
                b' '..=b'~' => crate::console::print(format_args!("{}", key as char)),
                _ => {}
            }
        }
        keys.fill(0);
    }
}

#[cfg(feature = "pi4")]
fn run() -> ! {
    println!("no interrupts on this board yet, stopping");
    board::uart::flush();
    arch::halt()
}
