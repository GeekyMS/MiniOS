//! The MiniOS kernel for the Raspberry Pi. Run it with `cargo kernel`.
#![cfg_attr(target_os = "none", no_std, no_main)]
#![deny(unsafe_code)]

// Only these two may contain `unsafe` (D47).
#[cfg(target_os = "none")]
#[allow(unsafe_code)]
mod arch;
#[cfg(target_os = "none")]
#[allow(unsafe_code)]
mod board;

#[cfg(target_os = "none")]
#[forbid(unsafe_code)]
mod console;
#[cfg(target_os = "none")]
#[forbid(unsafe_code)]
mod kmain;
#[cfg(target_os = "none")]
#[forbid(unsafe_code)]
mod panic;
#[cfg(all(target_os = "none", feature = "test-selfcheck"))]
#[forbid(unsafe_code)]
mod selfcheck;

// Lets `cargo test --workspace` build this crate on the Mac.
#[cfg(not(target_os = "none"))]
fn main() {
    eprintln!("this is a kernel: run it with `cargo kernel`");
}
