//! Sends the biggest message there is to a point nobody serves, and waits
//! for ever (D125). Many at once fill every kernel limit together. Holds
//! ticket 0: talk to that point. Ends when the point is closed.
#![no_std]
#![no_main]

use minios_user::{self as sys, FOREVER, MAX_MESSAGE, NO_SERVER};

minios_user::main!(main);

fn main() -> u64 {
    let mut m = [0x5a; MAX_MESSAGE];
    match sys::call(0, &mut m, MAX_MESSAGE, FOREVER) {
        Err(NO_SERVER) => 0,
        _ => 1,
    }
}
