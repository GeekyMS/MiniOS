//! Processor-specific code. One of the two places where `unsafe` is
//! allowed (D47); everything public here is safe to call.
//!
//! One kernel for two processors (D110): the ARM of the Pi and the x86-64
//! of a PC. Each has its own folder; `lock` and `memory` are shared, and
//! use the few instructions each processor folder provides.
#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(target_arch = "aarch64")]
pub use aarch64::*;

#[cfg(target_arch = "x86_64")]
mod x86_64;
#[cfg(target_arch = "x86_64")]
pub use x86_64::*;

pub mod lock;
pub mod memory;
