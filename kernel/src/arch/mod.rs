//! Processor-specific code (ARMv8-A). One of the two places where `unsafe`
//! is allowed (D47); everything public here is safe to call.
use core::arch::{asm, global_asm};

#[cfg(feature = "qemu-test")]
pub mod qemu;

global_asm!(include_str!("boot.s"));

unsafe extern "C" {
    fn __park() -> !;
}

/// Called by `boot.s` on core 0, at EL1, with a stack and zeroed `.bss`.
#[unsafe(no_mangle)]
extern "C" fn rust_entry() -> ! {
    crate::kmain::kernel_main()
}

/// Stops this core for good, with interrupts masked.
pub fn halt() -> ! {
    // SAFETY: masking interrupts touches no memory, and `__park` is an
    // endless loop that needs no stack or state.
    unsafe {
        asm!("msr daifset, #0xf", options(nomem, nostack));
        __park()
    }
}

macro_rules! read_register {
    ($(#[$doc:meta])* $name:ident, $reg:literal) => {
        $(#[$doc])*
        pub fn $name() -> u64 {
            let value: u64;
            // SAFETY: reading this register has no side effects and is
            // allowed at EL1.
            unsafe {
                asm!(concat!("mrs {}, ", $reg), out(reg) value,
                     options(nomem, nostack, preserves_flags));
            }
            value
        }
    };
}

read_register!(midr, "midr_el1");
read_register!(current_el_raw, "CurrentEL");
#[cfg(feature = "test-selfcheck")]
read_register!(daif, "daif");
#[cfg(feature = "test-selfcheck")]
read_register!(cpacr, "cpacr_el1");
#[cfg(feature = "test-selfcheck")]
read_register!(sctlr, "sctlr_el1");

/// The privilege level we run at: 1 for the kernel.
pub fn current_el() -> u64 {
    (current_el_raw() >> 2) & 3
}

/// Which processor model this is, such as 0xD03 for the Cortex-A53.
pub fn cpu_part() -> u64 {
    (midr() >> 4) & 0xfff
}

/// Uses a floating-point instruction, which the kernel forbids itself.
#[cfg(feature = "test-fault")]
pub fn use_floating_point() {
    // SAFETY: expected to trap into the parking vectors. If it does not, it
    // only clears d0, which no code in this soft-float kernel uses.
    unsafe {
        asm!(
            ".arch_extension fp",
            "fmov d0, xzr",
            options(nomem, nostack)
        );
    }
}

/// Makes the firmware send cores 1-3 into `_start`, as a misbehaving
/// firmware would.
#[cfg(feature = "test-cores")]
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
