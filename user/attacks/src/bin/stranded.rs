//! The caller of `bad_server`: every bad answer and the crash reach it as
//! refusals, and it is never left waiting. Holds ticket 0: talk to that
//! server, stamped 5.
#![no_std]
#![no_main]

use attacks::Checks;
use minios_user::{self as sys, FOREVER, NO_SERVER, TOO_BIG};

const SERVER: u64 = 0;

minios_user::main!(main);

fn main() -> u64 {
    match ask() {
        Ok(()) => 0,
        Err(check) => check,
    }
}

fn ask() -> Result<(), u64> {
    let mut c = Checks(0);
    let mut m = [0u8; 64];
    m[..5].copy_from_slice(b"aaaaa");
    c.expect(sys::call(SERVER, &mut m, 5, FOREVER) == Err(TOO_BIG))?;
    m[0] = b'b';
    let answer = sys::call(SERVER, &mut m, 1, FOREVER);
    c.expect(matches!(answer, Ok((4, Some(_)))) && &m[..4] == b"four")?;
    // The server takes this one and moves on without answering.
    c.expect(sys::call(SERVER, &mut m, 1, FOREVER) == Err(NO_SERVER))?;
    c.expect(sys::call(SERVER, &mut m[..16], 1, FOREVER) == Err(TOO_BIG))?;
    // The server crashes holding this call.
    c.expect(sys::call(SERVER, &mut m, 1, FOREVER) == Err(NO_SERVER))?;
    c.expect(sys::call(SERVER, &mut m, 1, FOREVER) == Err(NO_SERVER))?;
    // The ticket it was handed is for the same, now gone, server.
    if let Ok((_, Some(given))) = answer {
        c.expect(sys::call(given, &mut m, 1, FOREVER) == Err(NO_SERVER))?;
    }
    Ok(())
}
