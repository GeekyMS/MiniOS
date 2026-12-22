//! A command, started by the shell, that tries what a command must not do
//! (D94 to D98). Holds ticket 0, print, and ticket 1, the program list, as
//! the shell gives every `programs` command. Started as
//! `shell_attacks hello there`. Exits with the number of the first check
//! that fails, or 0.
#![no_std]
#![no_main]

use attacks::{Checks, raw};
use minios_user::{self as sys, BAD_ADDRESS, MAX_TEXT, NO_SUCH_TICKET, TOO_BIG};

const PRINT: u64 = 0;
const PROGRAMS: u64 = 1;

const START_WITH: u64 = 12;
const TEXT: u64 = 13;
const READ_KEYS: u64 = 14;
const SHOW: u64 = 15;
const STOP: u64 = 16;
const CHECK: u64 = 17;
const LIST_PROGRAMS: u64 = 18;

minios_user::main!(main);

fn main() -> u64 {
    match attack() {
        Ok(()) => 0,
        Err(check) => check,
    }
}

fn address(bytes: &mut [u8]) -> u64 {
    bytes.as_mut_ptr().expose_provenance() as u64
}

fn attack() -> Result<(), u64> {
    let mut c = Checks(0);
    let mut buffer = [0; MAX_TEXT];

    // Its text is the rest of its line, and only that.
    let n = sys::text(&mut buffer);
    c.expect(&buffer[..n] == b"hello there")?;
    c.expect(raw(TEXT, 0, 256, 0, 0) == Err(BAD_ADDRESS))?;
    c.expect(raw(TEXT, address(&mut buffer), 3, 0, 0) == Err(TOO_BIG))?;

    // No keyboard: it cannot read what is typed, show text untagged, or
    // pass for the shell, whatever ticket it names (D94).
    let at = address(&mut buffer);
    for ticket in [PRINT, PROGRAMS, 2, 3, 15, 16, 1 << 32, u64::MAX] {
        c.expect(raw(READ_KEYS, ticket, at, 64, 0) == Err(NO_SUCH_TICKET))?;
        c.expect(raw(SHOW, ticket, at, 1, 0) == Err(NO_SUCH_TICKET))?;
        // It started nothing, so it can stop nothing (D98).
        c.expect(raw(STOP, ticket, 0, 0, 0) == Err(NO_SUCH_TICKET))?;
        c.expect(raw(CHECK, ticket, 0, 0, 0) == Err(NO_SUCH_TICKET))?;
        // And it holds no start ticket.
        c.expect(raw(START_WITH, ticket, 1 << 16, 0, 0) == Err(NO_SUCH_TICKET))?;
    }
    c.expect(raw(START_WITH, 0, 1 << 16, 0, 257 << 48) == Err(TOO_BIG))?;

    // The program list: names and numbers, nothing more (D97).
    let mut found = [false; 3];
    let mut count = 0;
    while let Ok(Some(p)) = sys::list_programs(PROGRAMS, count) {
        let name = p.name();
        c.expect(!name.is_empty() && name.iter().all(|b| b.is_ascii_graphic()))?;
        c.expect(p.limit_kb > 0)?;
        for (seen, wanted) in found
            .iter_mut()
            .zip([&b"shell"[..], b"shell_attacks", b"fs"])
        {
            *seen |= name == wanted;
        }
        if name == b"shell_attacks" {
            c.expect(p.limit_kb == 128 && !p.ending)?;
        }
        count += 1;
        if count > 200 {
            break;
        }
    }
    c.expect(found == [true; 3])?;
    c.expect(sys::list_programs(PRINT, 0) == Err(NO_SUCH_TICKET))?;
    c.expect(raw(LIST_PROGRAMS, PROGRAMS, 0, at, 3) == Err(TOO_BIG))?;
    c.expect(raw(LIST_PROGRAMS, PROGRAMS, 0, 0, 64) == Err(BAD_ADDRESS))?;
    let past = raw(LIST_PROGRAMS, PROGRAMS, u64::MAX, at, 64);
    c.expect(past.map(|(n, _)| n) == Ok(0))?;
    // Given up, it is gone.
    c.expect(sys::drop_ticket(PROGRAMS).is_ok())?;
    c.expect(sys::list_programs(PROGRAMS, 0) == Err(NO_SUCH_TICKET))?;
    Ok(())
}
