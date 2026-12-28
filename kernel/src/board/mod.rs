//! Board-specific code: addresses and devices. One of the two places where
//! `unsafe` is allowed (D47).
//!
//! The Pi 3 and 4, or a PC (D110).
mod mmio;

#[cfg(target_arch = "aarch64")]
mod pi;
#[cfg(target_arch = "aarch64")]
pub use pi::*;

#[cfg(target_arch = "x86_64")]
mod pc;
#[cfg(target_arch = "x86_64")]
pub use pc::*;
