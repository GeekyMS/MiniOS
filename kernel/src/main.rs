//! The MiniOS kernel for the Raspberry Pi. Run it with `cargo kernel`.
#![cfg_attr(target_os = "none", no_std, no_main)]
#![deny(unsafe_code)]

#[cfg(target_os = "none")]
extern crate alloc;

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
mod crash;
#[cfg(all(
    target_os = "none",
    not(any(feature = "pi4", feature = "test-threads"))
))]
#[forbid(unsafe_code)]
mod demo;
#[cfg(all(target_os = "none", not(feature = "pi4")))]
#[forbid(unsafe_code)]
mod interrupts;
#[cfg(target_os = "none")]
#[forbid(unsafe_code)]
mod kmain;
// The rest are also built on the Mac, where their tests run.
#[cfg(any(test, target_os = "none"))]
#[forbid(unsafe_code)]
// Nothing gives frames back until programs do (B5), except the tests.
#[cfg_attr(not(feature = "test-memory"), allow(dead_code))]
mod frames;
#[cfg(any(test, target_os = "none"))]
#[forbid(unsafe_code)]
mod heap;
#[cfg(all(target_os = "none", feature = "test-memory"))]
#[forbid(unsafe_code)]
mod memcheck;
#[cfg(any(test, target_os = "none"))]
#[forbid(unsafe_code)]
mod paging;
#[cfg(any(test, all(target_os = "none", not(feature = "pi4"))))]
#[forbid(unsafe_code)]
#[cfg_attr(feature = "test-threads", allow(dead_code))]
mod ring;
#[cfg(all(target_os = "none", feature = "qemu-test"))]
#[forbid(unsafe_code)]
mod sabotage;
#[cfg(all(target_os = "none", feature = "test-selfcheck"))]
#[forbid(unsafe_code)]
mod selfcheck;
#[cfg(any(test, all(target_os = "none", not(feature = "pi4"))))]
#[forbid(unsafe_code)]
mod slots;
#[cfg(all(target_os = "none", feature = "test-threads"))]
#[forbid(unsafe_code)]
mod threadcheck;
#[cfg(all(target_os = "none", not(feature = "pi4")))]
#[forbid(unsafe_code)]
mod threads;

// Lets `cargo test --workspace` build this crate on the Mac.
#[cfg(not(target_os = "none"))]
fn main() {
    eprintln!("this is a kernel: run it with `cargo kernel`");
}
