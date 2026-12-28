//! Leaves QEMU with an exit code, for tests. A debugging back door, so it
//! must never be in a real kernel (D49).
#[cfg(not(debug_assertions))]
compile_error!("test features must not be used in a release build (D49)");

#[cfg_attr(
    not(any(
        feature = "test-selfcheck",
        feature = "test-registers",
        feature = "test-memory",
        feature = "test-threads"
    )),
    allow(dead_code)
)]
pub fn exit(code: u64) -> ! {
    const SYS_EXIT: u64 = 0x18;
    const APPLICATION_EXIT: u64 = 0x2_0026;
    let block = [APPLICATION_EXIT, code];
    // SAFETY: QEMU only reads `block`, which outlives the call.
    unsafe {
        core::arch::asm!("hlt #0xf000", in("x0") SYS_EXIT, in("x1") block.as_ptr(),
                         lateout("x0") _, options(nostack));
    }
    super::halt()
}
