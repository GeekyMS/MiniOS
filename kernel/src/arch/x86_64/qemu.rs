//! Leaves QEMU with an exit code, for tests. A debugging back door, so it
//! must never be in a real kernel (D49).
#[cfg(not(debug_assertions))]
compile_error!("test features must not be used in a release build (D49)");

#[cfg(any(
    feature = "pi4",
    feature = "test-cores",
    feature = "test-hvc",
    feature = "test-smc",
    feature = "test-dma",
    feature = "test-programs",
    feature = "test-shell",
    feature = "test-shell-restart",
    feature = "test-peek-program",
    feature = "test-peek-pool"
))]
compile_error!("this test is for the Pi only, for now");

#[cfg_attr(
    not(any(
        feature = "test-selfcheck",
        feature = "test-registers",
        feature = "test-memory",
        feature = "test-threads"
    )),
    allow(dead_code)
)]
/// QEMU's exit code is `code * 2 + 1`.
pub fn exit(code: u64) -> ! {
    // The port of QEMU's exit device (`-device isa-debug-exit`).
    const EXIT_PORT: u16 = 0xf4;
    // SAFETY: on QEMU this ends the machine; elsewhere the port is unused.
    unsafe {
        core::arch::asm!("out dx, eax", in("dx") EXIT_PORT, in("eax") code as u32,
                         options(nomem, nostack, preserves_flags));
    }
    super::halt()
}
