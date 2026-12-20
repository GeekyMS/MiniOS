//! Picks the misbehaviour a test asked for (test builds only).
#![allow(unreachable_code)]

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
    #[cfg(feature = "test-bad-stack")]
    crate::arch::sabotage::break_the_stack();
    #[cfg(not(any(
        feature = "test-cores",
        feature = "test-registers",
        feature = "test-release-report"
    )))]
    crate::console::println!("SURVIVED");
}
