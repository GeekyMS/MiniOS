//! A server that answers too late (D106). Holds ticket 0: serve its point.
//! Its one caller is `patient`.
#![no_std]
#![no_main]

use minios_user::{self as sys};

const SERVE: u64 = 0;

minios_user::main!(main);

fn main() -> u64 {
    let mut m = [0u8; 64];
    // The first call: answered only after its caller has given up on it.
    if sys::receive(SERVE, &mut m).is_err() {
        return 50;
    }
    sys::sleep(400);
    if sys::reply(SERVE, b"late", None).is_err() {
        return 51;
    }
    // The second call, answered at once.
    if sys::receive(SERVE, &mut m).is_err() {
        return 52;
    }
    if sys::reply(SERVE, b"second", None).is_err() {
        return 53;
    }
    0
}
