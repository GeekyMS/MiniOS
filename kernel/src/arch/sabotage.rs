//! Deliberate misbehaviour, so tests can see the defenses work (test builds
//! only).
#![allow(dead_code)]
use core::arch::asm;

/// Uses a floating-point instruction, which the kernel forbids itself.
pub fn use_floating_point() {
    // SAFETY: expected to fault. If it does not, it only clears d0, which no
    // code in this soft-float kernel uses.
    unsafe {
        asm!(
            ".arch_extension fp",
            "fmov d0, xzr",
            options(nomem, nostack)
        )
    };
}

/// Calls up to the hypervisor level.
pub fn call_el2() {
    // SAFETY: expected to stop the core.
    unsafe { asm!("hvc #0", options(nostack), clobber_abi("C")) };
}

/// Calls the firmware level.
pub fn call_el3() {
    // SAFETY: expected to stop the core.
    unsafe {
        asm!(
            ".inst 0xd4000003", /* smc #0 */
            options(nostack),
            clobber_abi("C")
        )
    };
}

/// Destroys the stack pointer, then uses it.
pub fn break_the_stack() -> ! {
    // SAFETY: deliberately not sound: it must fault on the first access and
    // never continue.
    unsafe {
        asm!(
            "mov x0, #0x90000000",
            "mov sp, x0",
            "str xzr, [sp, #-16]!",
            "b __park",
            options(noreturn)
        );
    }
}

/// Makes the firmware send cores 1-3 into `_start`, as a misbehaving
/// firmware would.
pub fn wake_other_cores() {
    unsafe extern "C" {
        fn _start();
    }
    for core in 1..4 {
        let slot = core::ptr::without_provenance_mut::<u64>(0xd8 + 8 * core);
        // SAFETY: the firmware's wait loop reads each core's start address
        // from this slot; nothing else uses it.
        unsafe { slot.write_volatile(_start as *const () as u64) };
    }
    // SAFETY: wakes cores waiting in `wfe`, touches no memory of ours.
    unsafe { asm!("dsb sy", "sev", options(nostack)) };
}

/// Fills the registers an interrupt handler may use, sits through several
/// interrupts, and returns whether every value is still there.
#[cfg(not(feature = "pi4"))]
pub fn registers_survive_interrupts() -> bool {
    let damage: u64;
    // SAFETY: changes only registers that are declared below.
    unsafe {
        asm!(
            ".irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,30",
            "mov x\\n, #(\\n + 1000)",
            ".endr",
            ".rept 10",
            "wfi",
            ".endr",
            "mov x20, xzr",
            ".irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,30",
            "sub x\\n, x\\n, #(\\n + 1000)",
            "orr x20, x20, x\\n",
            ".endr",
            out("x20") damage,
            clobber_abi("C"),
        );
    }
    damage == 0
}
