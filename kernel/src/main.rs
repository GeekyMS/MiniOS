//! The MiniOS kernel, for the Raspberry Pi and for a PC (D110). Run it with
//! `cargo kernel` (Pi) or `cargo pc` (PC).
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

// `threads` and `programs`: the Pi 3 and the PC (see `build.rs`).
// The PC's firmware tables, for its IOMMU (D130).
#[cfg(any(test, target_arch = "x86_64"))]
#[forbid(unsafe_code)]
mod acpi;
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
#[cfg(any(test, target_arch = "x86_64"))]
#[forbid(unsafe_code)]
mod keys;
#[cfg(all(target_os = "none", feature = "test-shell"))]
#[forbid(unsafe_code)]
mod keyscan;
#[cfg(target_os = "none")]
#[forbid(unsafe_code)]
mod kmain;
// The PC's IOMMU table entries (D127, D131).
#[cfg(any(test, target_arch = "x86_64"))]
#[forbid(unsafe_code)]
mod vtd_format;
// The rest are also built on the Mac, where their tests run.
#[cfg(any(test, programs))]
#[forbid(unsafe_code)]
mod elf;
#[cfg(any(test, target_arch = "x86_64"))]
// WHY: on the Mac only the tests use it, not the PC screen.
#[cfg_attr(not(target_os = "none"), allow(dead_code))]
#[forbid(unsafe_code)]
mod font;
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
// The Pi 4 has no programs, and so needs no page rules for them (D54).
#[cfg_attr(feature = "pi4", allow(dead_code))]
mod paging;
#[cfg(any(test, programs))]
#[forbid(unsafe_code)]
// Each machine uses one of the two tables: MBR on the Pi, GPT on the PC.
#[cfg_attr(target_os = "none", allow(dead_code))]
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
#[cfg(any(test, target_arch = "x86_64"))]
// WHY: on the Mac only the tests use it, not the PC screen.
#[cfg_attr(not(target_os = "none"), allow(dead_code))]
#[forbid(unsafe_code)]
mod screen;
#[cfg(any(test, programs))]
#[forbid(unsafe_code)]
#[cfg_attr(target_arch = "x86_64", allow(dead_code))]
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
