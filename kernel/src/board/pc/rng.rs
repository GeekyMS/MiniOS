//! Random numbers, from the processor itself (RDRAND, required by D115).
pub fn init() {}

/// 64 random bits, or `None` if the processor gives none.
pub fn random() -> Option<u64> {
    crate::arch::random()
}
