//! The MiniOS kernel for the Raspberry Pi. Run it with `cargo kernel`.
#![cfg_attr(target_os = "none", no_std, no_main)]
#![deny(unsafe_code)]
// The thread checks run without any programs.
#![cfg_attr(feature = "test-threads", allow(dead_code))]

#[cfg(target_os = "none")]
extern crate alloc;

// Only these two may contain `unsafe` (D47).
#[cfg(target_os = "none")]
#[allow(unsafe_code)]
mod arch;
#[cfg(target_os = "none")]
#[allow(unsafe_code)]
mod board;

#[cfg(any(test, all(target_os = "none", not(feature = "pi4"))))]
#[forbid(unsafe_code)]
mod allowance;
#[cfg(target_os = "none")]
#[forbid(unsafe_code)]
mod console;
#[cfg(target_os = "none")]
#[forbid(unsafe_code)]
mod crash;
#[cfg(all(
    target_os = "none",
    not(any(feature = "pi4", feature = "test-threads", feature = "test-programs"))
))]
#[forbid(unsafe_code)]
mod demo;
#[cfg(all(target_os = "none", not(feature = "pi4")))]
#[forbid(unsafe_code)]
mod disk;
#[cfg(all(target_os = "none", not(feature = "pi4")))]
#[forbid(unsafe_code)]
mod interrupts;
#[cfg(all(
    target_os = "none",
    not(any(feature = "pi4", feature = "test-threads"))
))]
#[forbid(unsafe_code)]
mod keeper;
#[cfg(all(target_os = "none", not(feature = "pi4")))]
#[forbid(unsafe_code)]
mod keyboard;
#[cfg(all(target_os = "none", feature = "test-shell"))]
#[forbid(unsafe_code)]
mod keyscan;
#[cfg(target_os = "none")]
#[forbid(unsafe_code)]
mod kmain;
// The rest are also built on the Mac, where their tests run.
#[cfg(any(test, all(target_os = "none", not(feature = "pi4"))))]
#[forbid(unsafe_code)]
mod elf;
#[cfg(any(test, target_os = "none"))]
#[forbid(unsafe_code)]
mod frames;
#[cfg(any(test, target_os = "none"))]
#[forbid(unsafe_code)]
mod heap;
#[cfg(any(test, all(target_os = "none", not(feature = "pi4"))))]
#[forbid(unsafe_code)]
mod layout;
#[cfg(all(target_os = "none", feature = "test-memory"))]
#[forbid(unsafe_code)]
mod memcheck;
#[cfg(any(test, target_os = "none"))]
#[forbid(unsafe_code)]
// Programs, and so their page rules, are Pi 3 only for now (D54).
#[cfg_attr(feature = "pi4", allow(dead_code))]
mod paging;
#[cfg(any(test, all(target_os = "none", not(feature = "pi4"))))]
#[forbid(unsafe_code)]
mod partition;
#[cfg(all(target_os = "none", feature = "test-programs"))]
#[forbid(unsafe_code)]
mod programcheck;
#[cfg(all(target_os = "none", not(feature = "pi4")))]
#[forbid(unsafe_code)]
mod programs;
#[cfg(any(test, all(target_os = "none", not(feature = "pi4"))))]
#[forbid(unsafe_code)]
mod requests;
#[cfg(any(test, all(target_os = "none", not(feature = "pi4"))))]
#[forbid(unsafe_code)]
#[cfg_attr(
    any(feature = "test-threads", feature = "test-programs"),
    allow(dead_code)
)]
mod ring;
#[cfg(all(target_os = "none", feature = "qemu-test"))]
#[forbid(unsafe_code)]
mod sabotage;
#[cfg(any(test, all(target_os = "none", not(feature = "pi4"))))]
#[forbid(unsafe_code)]
mod sd;
#[cfg(all(target_os = "none", feature = "test-selfcheck"))]
#[forbid(unsafe_code)]
mod selfcheck;
#[cfg(any(test, all(target_os = "none", not(feature = "pi4"))))]
#[forbid(unsafe_code)]
mod slots;
#[cfg(all(target_os = "none", not(feature = "pi4")))]
#[forbid(unsafe_code)]
mod space;
#[cfg(all(target_os = "none", not(feature = "pi4")))]
#[forbid(unsafe_code)]
mod talk;
#[cfg(all(target_os = "none", feature = "test-threads"))]
#[forbid(unsafe_code)]
mod threadcheck;
#[cfg(all(target_os = "none", not(feature = "pi4")))]
#[forbid(unsafe_code)]
mod threads;
#[cfg(any(test, all(target_os = "none", not(feature = "pi4"))))]
#[forbid(unsafe_code)]
mod tickets;

// Lets `cargo test --workspace` build this crate on the Mac.
#[cfg(not(target_os = "none"))]
fn main() {
    eprintln!("this is a kernel: run it with `cargo kernel`");
}
