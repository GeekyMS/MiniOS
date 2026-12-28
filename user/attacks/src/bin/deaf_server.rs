//! A server that takes a message and never answers (D106). Holds ticket 0:
//! serve its point. Test builds of the shell put it where the SD card's
//! file system would be.
#![no_std]
#![no_main]

use minios_user::{self as sys, FOREVER};

minios_user::main!(main);

fn main() -> u64 {
    let mut m = [0u8; 1024];
    let _ = sys::receive(0, &mut m);
    // Holds the caller's message for ever: taking another would answer it.
    loop {
        sys::sleep(FOREVER);
    }
}
