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

/// Shows the timer and echoes what is typed, until B4 gives the kernel
/// something to do.
#[cfg(not(feature = "pi4"))]
fn run() -> ! {
    use crate::interrupts;

    if let Err(why) = interrupts::start() {
        panic!("cannot start interrupts: {why}");
    }
    #[cfg(feature = "test-registers")]
    arch::qemu::exit(u64::from(!arch::sabotage::registers_survive_interrupts()));
    #[allow(unreachable_code)]
    run_loop()
}

#[cfg(not(feature = "pi4"))]
fn run_loop() -> ! {
    use crate::interrupts;

    println!("ready, type something");

    const SHOW_SECONDS: u64 = 5;
    let mut shown = 0;
    let mut lost = 0;
    loop {
        let seconds = arch::timer::uptime_ms() / 1000;
        if shown < SHOW_SECONDS && seconds > shown {
            shown += 1;
            println!("up {shown} s");
        }
        // Bounded, so that constant input cannot keep the rest of the loop
        // from running.
        for _ in 0..256 {
            let Some(byte) = interrupts::INPUT.pop() else {
                break;
            };
            echo(byte);
        }
        let now_lost = interrupts::INPUT.lost();
        if now_lost != lost {
            println!("\n[lost {} bytes of input]", now_lost.wrapping_sub(lost));
            lost = now_lost;
        }
        // An interrupt just before this line is noticed one tick late at
        // worst, because the timer always wakes us.
        arch::wait_for_interrupt();
    }
}

#[cfg(feature = "pi4")]
fn run() -> ! {
    println!("no interrupts on this board yet, stopping");
    board::uart::flush();
    arch::halt()
}

// WHY: only printable characters go back out. Anything else could be a
// control sequence that makes the terminal on the other end misbehave.
#[cfg(not(feature = "pi4"))]
fn echo(byte: u8) {
    match byte {
        b'\r' | b'\n' => println!(),
        b' '..=b'~' => board::uart::send(byte),
        _ => board::uart::send(b'?'),
    }
}
