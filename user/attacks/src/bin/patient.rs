//! A caller that gives up waiting (D106). Holds ticket 0: talk to
//! `late_server`. Exits with the number of the first check that fails.
#![no_std]
#![no_main]

use attacks::Checks;
use minios_user::{self as sys, FOREVER, TIMED_OUT};

const SERVER: u64 = 0;

minios_user::main!(main);

fn main() -> u64 {
    match calls() {
        Ok(()) => 0,
        Err(check) => check,
    }
}

fn calls() -> Result<(), u64> {
    let mut c = Checks(0);
    let mut m = [0u8; 64];
    m[..3].copy_from_slice(b"one");
    c.expect(sys::call(SERVER, &mut m, 3, 200) == Err(TIMED_OUT))?;
    // The server's late answer to the first call must not be taken for the
    // answer to this one.
    m[..3].copy_from_slice(b"two");
    let answer = sys::call(SERVER, &mut m, 3, FOREVER);
    c.expect(answer == Ok((6, None)))?;
    c.expect(&m[..6] == b"second")?;
    Ok(())
}
