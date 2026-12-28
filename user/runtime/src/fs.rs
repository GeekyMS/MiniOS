//! How programs talk to the file system program (D80 to D82). Shared by the
//! file system and the programs that use it.
//!
//! A request is one byte saying what, then its arguments. An answer is one
//! status byte, then what was asked for.
//! - OPEN path: through a folder ticket. Answers whether it is a folder and
//!   its size, and a new ticket for it (D87, D88).
//! - READ place(4) count(2): through a file ticket. Answers the bytes.
//! - LIST index(4): through a folder ticket. Answers whether entry `index`
//!   is a folder, its size and its name; NOT_FOUND past the last.
use crate::{MAX_MESSAGE, Refusal, call};

pub const OPEN: u8 = 1;
pub const READ: u8 = 2;
pub const LIST: u8 = 3;

/// How long a program waits for the file system to answer (D106).
pub const WAIT_MS: u64 = 5_000;

/// The most bytes one READ answers.
pub const MAX_READ: usize = 512;

pub const OK: u8 = 0;
pub const BAD_REQUEST: u8 = 1;
pub const NOT_FOUND: u8 = 2;
pub const BAD_PATH: u8 = 3;
pub const NOT_A_FOLDER: u8 = 4;
pub const NOT_A_FILE: u8 = 5;
pub const BROKEN_DISK: u8 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The kernel refused the call.
    Kernel(Refusal),
    /// The file system answered with this status.
    Fs(u8),
    /// The answer did not make sense.
    BadAnswer,
}

/// What OPEN or LIST found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    pub folder: bool,
    pub size: u32,
}

fn ask(
    ticket: u64,
    message: &mut [u8; MAX_MESSAGE],
    length: usize,
) -> Result<(usize, Option<u64>), Error> {
    let (got, given) = call(ticket, message, length, WAIT_MS).map_err(Error::Kernel)?;
    match message.first() {
        _ if got == 0 => Err(Error::BadAnswer),
        Some(&OK) => Ok((got, given)),
        Some(&status) => Err(Error::Fs(status)),
        None => Err(Error::BadAnswer),
    }
}

fn found(answer: &[u8]) -> Result<Found, Error> {
    let size = answer.get(2..6).ok_or(Error::BadAnswer)?;
    Ok(Found {
        folder: answer[1] != 0,
        size: u32::from_le_bytes([size[0], size[1], size[2], size[3]]),
    })
}

/// Opens `path` under a folder ticket. Returns the new ticket's number.
pub fn open(folder: u64, path: &[u8]) -> Result<(u64, Found), Error> {
    let mut m = [0; MAX_MESSAGE];
    let path = path.get(..MAX_MESSAGE - 1).unwrap_or(path);
    m[0] = OPEN;
    m[1..1 + path.len()].copy_from_slice(path);
    let (got, given) = ask(folder, &mut m, 1 + path.len())?;
    let what = found(&m[..got])?;
    Ok((given.ok_or(Error::BadAnswer)?, what))
}

/// Reads from `place` in a file into `out`. Returns how many bytes.
pub fn read(file: u64, place: u32, out: &mut [u8]) -> Result<usize, Error> {
    let mut done = 0;
    while done < out.len() {
        let want = (out.len() - done).min(MAX_READ);
        let mut m = [0; MAX_MESSAGE];
        m[0] = READ;
        let at = place.saturating_add(done as u32);
        m[1..5].copy_from_slice(&at.to_le_bytes());
        m[5..7].copy_from_slice(&(want as u16).to_le_bytes());
        let (got, _) = ask(file, &mut m, 7)?;
        let n = got - 1;
        if n > want {
            return Err(Error::BadAnswer);
        }
        out[done..done + n].copy_from_slice(&m[1..got]);
        done += n;
        if n < want {
            break;
        }
    }
    Ok(done)
}

/// Entry `index` of a folder: what it is, and its name in `name`. Returns
/// the name's length, or `None` past the last entry.
pub fn list(folder: u64, index: u32, name: &mut [u8; 12]) -> Result<Option<(Found, usize)>, Error> {
    let mut m = [0; MAX_MESSAGE];
    m[0] = LIST;
    m[1..5].copy_from_slice(&index.to_le_bytes());
    let got = match ask(folder, &mut m, 5) {
        Ok((got, _)) => got,
        Err(Error::Fs(NOT_FOUND)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let what = found(&m[..got])?;
    let n = got
        .checked_sub(6)
        .filter(|&n| n <= 12)
        .ok_or(Error::BadAnswer)?;
    name[..n].copy_from_slice(&m[6..got]);
    Ok(Some((what, n)))
}
