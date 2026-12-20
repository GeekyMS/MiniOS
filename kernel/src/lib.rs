//! The bare-metal kernel. Empty until B1: for now it only proves that the
//! core links into a `no_std` crate for the Pi.
#![no_std]

pub use minios_core as core_sched;
