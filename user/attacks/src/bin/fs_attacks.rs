//! Attacks the file system and the talking requests from the outside. Holds
//! one ticket: the whole test disk. Exits with the number of the first check
//! that fails, or 0.
#![no_std]
#![no_main]

use attacks::{Checks, raw};
use minios_user::fs::{self, BAD_PATH, BAD_REQUEST, Error, NOT_A_FILE, NOT_A_FOLDER, NOT_FOUND};
use minios_user::{
    self as sys, BAD_ADDRESS, MAX_MESSAGE, NO_ROOM, NO_SUCH_TICKET, Refusal, TOO_BIG,
};

const DISK: u64 = 0;
const CALL: u64 = 7;
const RECEIVE: u64 = 8;
const REPLY: u64 = 9;
const READ_BLOCK: u64 = 11;

minios_user::main!(main);

fn main() -> u64 {
    match attack() {
        Ok(()) => 0,
        Err(check) => check,
    }
}

fn status(e: Result<impl Sized, Error>) -> Option<u8> {
    match e {
        Err(Error::Fs(s)) => Some(s),
        _ => None,
    }
}

fn refusal<T>(r: Result<T, Refusal>) -> Option<Refusal> {
    r.err()
}

/// A raw call, with a message of `length` bytes in a buffer of `room`.
fn call(ticket: u64, message: &mut [u8], length: u64) -> Result<(u64, u64), Refusal> {
    let room = message.len() as u64;
    raw(CALL, ticket, message.as_mut_ptr() as u64, length, room)
}

fn attack() -> Result<(), u64> {
    let mut c = Checks(0);
    // Climbing out, or starting from the top, is refused (D81, D88).
    for path in [
        &b"../SECRET/KEY.TXT"[..],
        b"/SECRET/KEY.TXT",
        b"DOCS/../SECRET/KEY.TXT",
        b"./HELLO.TXT",
        b"DOCS//NOTE.TXT",
        b"",
    ] {
        c.expect(status(fs::open(DISK, path)) == Some(BAD_PATH))?;
    }
    let Ok((docs, _)) = fs::open(DISK, b"DOCS") else {
        return Err(100);
    };
    // From the narrower ticket, the rest of the disk is out of reach.
    c.expect(status(fs::open(docs, b"../SECRET/KEY.TXT")) == Some(BAD_PATH))?;
    c.expect(status(fs::open(docs, b"SECRET/KEY.TXT")) == Some(NOT_FOUND))?;
    c.expect(status(fs::open(docs, b"KEY.TXT")) == Some(NOT_FOUND))?;
    c.expect(status(fs::open(docs, b"HELLO.TXT")) == Some(NOT_FOUND))?;
    // Tickets are for what they name only.
    let Ok((note, found)) = fs::open(docs, b"NOTE.TXT") else {
        return Err(101);
    };
    c.expect(!found.folder && found.size > 0)?;
    c.expect(status(fs::open(note, b"X")) == Some(NOT_A_FOLDER))?;
    c.expect(status(fs::read(docs, 0, &mut [0; 8])) == Some(NOT_A_FILE))?;
    c.expect(status(fs::list(note, 0, &mut [0; 12])) == Some(NOT_A_FOLDER))?;
    // Reading past the end gives nothing; a long file comes in pieces.
    c.expect(fs::read(note, found.size, &mut [0; 8]) == Ok(0))?;
    c.expect(fs::read(note, u32::MAX, &mut [0; 8]) == Ok(0))?;
    let mut long = [0; 3000];
    let Ok((long_file, _)) = fs::open(docs, b"LONG.TXT") else {
        return Err(102);
    };
    c.expect(fs::read(long_file, 0, &mut long) == Ok(3000) && long.iter().all(|&b| b == b'x'))?;
    c.expect(fs::list(docs, u32::MAX, &mut [0; 12]) == Ok(None))?;

    // Messages the file system does not expect.
    let mut m = [0; MAX_MESSAGE];
    for (bytes, length) in [
        (&[][..], 0),
        (&[99][..], 1),
        (&[fs::READ][..], 1),
        (&[fs::LIST, 1][..], 2),
    ] {
        m[..bytes.len()].copy_from_slice(bytes);
        let answer = call(DISK, &mut m, length);
        c.expect(answer.is_ok_and(|(n, t)| n == 1 && t == u64::MAX) && m[0] == BAD_REQUEST)?;
    }

    // Tickets it does not hold, or of the wrong kind.
    for forged in [9, 15, 16, 1 << 40, u64::MAX] {
        c.expect(refusal(call(forged, &mut m, 1)) == Some(NO_SUCH_TICKET))?;
    }
    c.expect(refusal(raw(RECEIVE, DISK, m.as_mut_ptr() as u64, 16, 0)) == Some(NO_SUCH_TICKET))?;
    c.expect(refusal(raw(REPLY, DISK, m.as_ptr() as u64, 1, 0)) == Some(NO_SUCH_TICKET))?;
    c.expect(refusal(raw(READ_BLOCK, DISK, 0, m.as_mut_ptr() as u64, 0)) == Some(NO_SUCH_TICKET))?;

    // Bad places for messages: none of its memory, too long, or memory the
    // kernel must not write for it, such as its own code.
    let code = (main as fn() -> u64) as usize as u64;
    for address in [0, 0x10, u64::MAX - 4, 0xffff_0000_0000_0000] {
        c.expect(refusal(raw(CALL, DISK, address, 1, 16)) == Some(BAD_ADDRESS))?;
    }
    c.expect(refusal(raw(CALL, DISK, code, 1, 16)) == Some(BAD_ADDRESS))?;
    // Nothing to write there yet, but the answer will not fit.
    c.expect(refusal(raw(CALL, DISK, code, 0, 0)) == Some(TOO_BIG))?;
    c.expect(
        refusal(raw(
            CALL,
            DISK,
            m.as_mut_ptr() as u64,
            MAX_MESSAGE as u64 + 1,
            16,
        )) == Some(TOO_BIG),
    )?;
    // An answer bigger than the room it gave.
    m[..5].copy_from_slice(&[fs::READ, 0, 0, 0, 0]);
    m[5..7].copy_from_slice(&100u16.to_le_bytes());
    let mut small = [0; 8];
    small[..7].copy_from_slice(&m[..7]);
    c.expect(refusal(call(note, &mut small, 7)) == Some(TOO_BIG))?;

    // Filling the ticket list: refused, then fine again after giving one up.
    let mut opened = [0; 16];
    let mut n = 0;
    loop {
        match fs::open(docs, b"EMPTY.TXT") {
            Ok((t, _)) if n < opened.len() => {
                opened[n] = t;
                n += 1;
            }
            Err(Error::Kernel(NO_ROOM)) => break,
            _ => return Err(103),
        }
    }
    c.expect(n > 0)?;
    c.expect(sys::drop_ticket(opened[0]).is_ok())?;
    c.expect(refusal(call(opened[0], &mut m, 1)) == Some(NO_SUCH_TICKET))?;
    c.expect(sys::drop_ticket(opened[0]) == Err(NO_SUCH_TICKET))?;
    c.expect(fs::open(docs, b"EMPTY.TXT").is_ok())?;
    c.expect(sys::drop_ticket(u64::MAX) == Err(NO_SUCH_TICKET))?;
    Ok(())
}
