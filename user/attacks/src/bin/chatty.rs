//! Prints 16 KB as fast as it can (D107). Holds ticket 0: print.
#![no_std]
#![no_main]

use minios_user::{self as sys};

minios_user::main!(main);

fn main() -> u64 {
    let mut line = [b'z'; 1024];
    line[1023] = b'\n';
    for _ in 0..16 {
        if sys::write(0, &line).is_err() {
            return 1;
        }
    }
    0
}
