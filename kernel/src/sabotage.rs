//! Picks the misbehaviour a test asked for (test builds only).
#![allow(unreachable_code, unconditional_recursion)]

pub fn run() {
    #[cfg(feature = "test-selfcheck")]
    crate::selfcheck::run();
    #[cfg(feature = "test-panic")]
    panic!("deliberate test crash");
    #[cfg(feature = "test-cores")]
    crate::arch::sabotage::wake_other_cores();

    #[cfg(feature = "test-fault")]
    crate::arch::sabotage::use_floating_point();
    #[cfg(feature = "test-hvc")]
    crate::arch::sabotage::call_el2();
    #[cfg(feature = "test-smc")]
    crate::arch::sabotage::call_el3();
    #[cfg(feature = "test-bad-address")]
    crate::board::uart::touch_nothing();
    #[cfg(feature = "test-memory")]
    crate::memcheck::run();
    #[cfg(feature = "test-write-code")]
    crate::arch::sabotage::write_code();
    #[cfg(feature = "test-write-constant")]
    crate::arch::sabotage::write_constant();
    #[cfg(feature = "test-run-data")]
    crate::arch::sabotage::run_data();
    #[cfg(feature = "test-null")]
    crate::arch::sabotage::read_null();
    #[cfg(feature = "test-dma")]
    crate::board::uart::touch_dma();
    #[cfg(feature = "test-stack-overflow")]
    recurse(0);
    #[cfg(feature = "test-heap-overflow")]
    crate::arch::sabotage::overflow_heap();
    #[cfg(feature = "test-bad-stack")]
    crate::arch::sabotage::break_the_stack();
    #[cfg(not(any(
        feature = "test-cores",
        feature = "test-registers",
        feature = "test-threads",
        feature = "test-thread-panic",
        feature = "test-thread-overflow",
        feature = "test-release-report",
        feature = "test-programs",
        feature = "test-peek-program",
        feature = "test-peek-pool",
        feature = "test-shell",
        feature = "test-shell-restart"
    )))]
    crate::console::println!("SURVIVED");
}

/// Each call uses two pages of stack, so a guard page that is only one page
/// big could be stepped over.
#[cfg(any(feature = "test-stack-overflow", feature = "test-thread-overflow"))]
pub fn recurse(depth: u8) -> u8 {
    let frame = core::hint::black_box([depth; 8192]);
    recurse(frame[0].wrapping_add(1)).wrapping_add(frame[8191])
}

/// A thread that crashes, for the tests that the whole machine stops.
#[cfg(any(feature = "test-thread-panic", feature = "test-thread-overflow"))]
pub fn broken() {
    let entry: crate::threads::Entry = |_| {
        #[cfg(feature = "test-thread-panic")]
        panic!("deliberate thread crash");
        #[cfg(feature = "test-thread-overflow")]
        {
            let here = 0_u8;
            crate::console::println!("stack {:#018x}", (&raw const here).addr());
            crate::sabotage::recurse(0);
        }
    };
    if let Err(why) = crate::threads::spawn("broken", 0, entry, 0) {
        panic!("cannot start broken: {why:?}");
    }
    loop {
        crate::threads::sleep_ms(1000);
    }
}
