//! A server that breaks every rule it can, then crashes while holding a
//! caller. Its one caller is `stranded`. Holds ticket 0: serve its point.
#![no_std]
#![no_main]

use attacks::{Checks, raw};
use minios_user::{self as sys, BAD_ADDRESS, NO_CALLER, NO_SUCH_TICKET, TOO_BIG};

const SERVE: u64 = 0;
const RECEIVE: u64 = 8;
const REPLY: u64 = 9;

minios_user::main!(main);

fn main() -> u64 {
    match serve() {
        Ok(()) => 0,
        Err(check) => check,
    }
}

fn serve() -> Result<(), u64> {
    let mut c = Checks(0);
    let mut m = [0u8; 1024];
    // Answering when nobody asked, or with a ticket it does not hold.
    c.expect(sys::reply(SERVE, b"x", None) == Err(NO_CALLER))?;
    c.expect(sys::reply(5, b"x", None) == Err(NO_SUCH_TICKET))?;
    // Asking the kernel to put a message into its own code.
    let code = (main as fn() -> u64) as usize as u64;
    c.expect(raw(RECEIVE, SERVE, code, 16, 0) == Err(BAD_ADDRESS))?;
    // Room for 2 bytes: the caller's 5-byte message is refused, not cut.
    let (n, badge) = sys::receive(SERVE, &mut m[..2]).map_err(|_| 50u64)?;
    // The first message that fits is the 1-byte one.
    c.expect(n == 1 && m[0] == b'b' && badge == 5)?;
    // An answer too long to send at all, then a real one with a ticket.
    c.expect(raw(REPLY, SERVE, m.as_ptr() as u64, 1025, u64::MAX) == Err(TOO_BIG))?;
    c.expect(sys::reply(SERVE, b"four", Some(77)).is_ok())?;
    c.expect(sys::reply(SERVE, b"again", None) == Err(NO_CALLER))?;
    // Takes a message and abandons it by taking the next: that caller is
    // told, not left waiting.
    sys::receive(SERVE, &mut m).map_err(|_| 54u64)?;
    // The next caller gave room for 16 bytes; this answer will not fit.
    let (_, badge) = sys::receive(SERVE, &mut m).map_err(|_| 51u64)?;
    c.expect(badge == 5)?;
    c.expect(sys::reply(SERVE, &[b'y'; 100], None).is_ok())?;
    // Takes one more message, then crashes without answering.
    let (_, _) = sys::receive(SERVE, &mut m).map_err(|_| 52u64)?;
    let nowhere = core::hint::black_box(0x10 as *const u8);
    // SAFETY: none. Crashing is the point.
    let _ = unsafe { nowhere.read_volatile() };
    Err(53)
}
