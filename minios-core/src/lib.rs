//! The scheduler core, shared by the Mac version and the kernel.
//!
//! It has no access to `std`, so it cannot read a clock, do I/O or spawn
//! threads: the driver passes time and events in (D1, D29).
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
// Only the test harness needs it.
#[cfg(test)]
extern crate std;

pub mod cfs;
pub mod executor;
pub mod indexed_heap;
pub mod manager;
pub mod process;
pub mod process_table;
pub mod ready_queue;
pub mod scheduler;
pub mod stats;
