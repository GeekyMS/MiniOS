//! The MiniOS kernel, for the Raspberry Pi and for a PC (D110). Run it with
//! `cargo kernel` (Pi) or `cargo pc` (PC).
#![cfg_attr(target_os = "none", no_std, no_main)]
#![deny(unsafe_code)]
// The thread checks run without any programs.
#![cfg_attr(feature = "test-threads", allow(dead_code))]
// Until B9b the PC has threads but no programs, so some shared code is not
// used there yet.
#![cfg_attr(all(threads, not(programs)), allow(dead_code))]

#[cfg(target_os = "none")]
extern crate alloc;

// Only these two may contain `unsafe` (D47).
#[cfg(target_os = "none")]
#[allow(unsafe_code)]
mod arch;
#[cfg(target_os = "none")]
#[allow(unsafe_code)]
mod board;

// `threads`: the Pi 3 and the PC. `programs`: the Pi 3 (see `build.rs`).
#[cfg(any(test, programs))]
#[forbid(unsafe_code)]
mod allowance;
#[cfg(target_os = "none")]
#[forbid(unsafe_code)]
mod console;
#[cfg(target_os = "none")]
#[forbid(unsafe_code)]
mod crash;
#[cfg(all(
    programs,
    not(any(feature = "test-threads", feature = "test-programs"))
))]
#[forbid(unsafe_code)]
mod demo;
#[cfg(programs)]
#[forbid(unsafe_code)]
mod disk;
#[cfg(any(test, target_arch = "x86_64"))]
#[forbid(unsafe_code)]
mod handover;
#[cfg(threads)]
#[forbid(unsafe_code)]
mod interrupts;
#[cfg(all(programs, not(feature = "test-threads")))]
#[forbid(unsafe_code)]
mod keeper;
#[cfg(threads)]
#[forbid(unsafe_code)]
mod keyboard;
#[cfg(all(target_os = "none", feature = "test-shell"))]
#[forbid(unsafe_code)]
mod keyscan;
#[cfg(target_os = "none")]
#[forbid(unsafe_code)]
mod kmain;
// The rest are also built on the Mac, where their tests run.
#[cfg(any(test, programs))]
#[forbid(unsafe_code)]
mod elf;
#[cfg(any(test, target_os = "none"))]
#[forbid(unsafe_code)]
mod frames;
#[cfg(any(test, target_os = "none"))]
#[forbid(unsafe_code)]
mod heap;
#[cfg(any(test, programs))]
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
#[cfg(any(test, programs))]
#[forbid(unsafe_code)]
mod partition;
#[cfg(all(target_os = "none", feature = "test-programs"))]
#[forbid(unsafe_code)]
mod programcheck;
#[cfg(programs)]
#[forbid(unsafe_code)]
mod programs;
#[cfg(any(test, programs))]
#[forbid(unsafe_code)]
mod requests;
#[cfg(any(test, threads))]
#[forbid(unsafe_code)]
#[cfg_attr(
    any(feature = "test-threads", feature = "test-programs"),
    allow(dead_code)
)]
mod ring;
#[cfg(all(target_os = "none", feature = "qemu-test"))]
#[forbid(unsafe_code)]
mod sabotage;
#[cfg(any(test, programs))]
#[forbid(unsafe_code)]
mod sd;
#[cfg(all(target_os = "none", feature = "test-selfcheck"))]
#[forbid(unsafe_code)]
mod selfcheck;
#[cfg(any(test, threads))]
#[forbid(unsafe_code)]
mod slots;
#[cfg(programs)]
#[forbid(unsafe_code)]
mod space;
#[cfg(programs)]
#[forbid(unsafe_code)]
mod talk;
#[cfg(all(target_os = "none", feature = "test-threads"))]
#[forbid(unsafe_code)]
mod threadcheck;
#[cfg(threads)]
#[forbid(unsafe_code)]
mod threads;
#[cfg(any(test, programs))]
#[forbid(unsafe_code)]
mod tickets;

// Lets `cargo test --workspace` build this crate on the Mac.
#[cfg(not(target_os = "none"))]
fn main() {
    eprintln!("this is a kernel: run it with `cargo kernel`");
}
