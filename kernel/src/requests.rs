//! The requests a program can make, read from its registers: the number in
//! x8, the arguments in x0 to x2, the answer back in x0 (and x1 for wait).
//! Anything that needs permission names the ticket for it (D66).
use crate::layout::MAX_EXTRA;
use crate::paging::PAGE;

/// The most bytes one write may show.
pub const MAX_WRITE: usize = 1024;
/// The most pages one request for memory may add.
pub const MAX_GROW_PAGES: u64 = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Exit(u64),
    Write {
        ticket: u64,
        address: u64,
        length: u64,
    },
    GiveWay,
    Sleep {
        ms: u64,
    },
    Grow {
        pages: u64,
    },
    /// Start the program a start ticket names, lending it `limit` bytes of
    /// this program's memory and the tickets numbered in `chosen` (D74).
    Start {
        ticket: u64,
        limit: u64,
        chosen: u64,
    },
    /// Wait for a program this one started (D77).
    Wait {
        ticket: u64,
    },
}

/// Why a request was refused (D67). The program gets the negative number.
// Some are only made by the kernel's own code, which the Mac does not build.
#[cfg_attr(not(target_os = "none"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u64)]
pub enum Refusal {
    NotARequest = 1,
    BadAddress = 2,
    TooBig = 3,
    OverLimit = 4,
    NoMemory = 5,
    /// The number is not a ticket it holds, or not the right kind.
    NoTicket = 6,
    /// Its ticket list is full.
    NoRoom = 7,
}

impl Refusal {
    pub fn answer(self) -> u64 {
        (self as u64).wrapping_neg()
    }
}

pub fn decode(number: u64, arguments: [u64; 3]) -> Result<Request, Refusal> {
    let [a, b, c] = arguments;
    match number {
        0 => Ok(Request::Exit(a)),
        1 if c > MAX_WRITE as u64 => Err(Refusal::TooBig),
        1 => Ok(Request::Write {
            ticket: a,
            address: b,
            length: c,
        }),
        2 => Ok(Request::GiveWay),
        3 => Ok(Request::Sleep { ms: a }),
        4 if a == 0 || a > MAX_GROW_PAGES => Err(Refusal::TooBig),
        4 => Ok(Request::Grow { pages: a }),
        5 => Ok(Request::Start {
            ticket: a,
            limit: b,
            chosen: c,
        }),
        6 => Ok(Request::Wait { ticket: a }),
        _ => Err(Refusal::NotARequest),
    }
}

const _: () = assert!(MAX_GROW_PAGES as usize * PAGE <= MAX_EXTRA);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_decode() {
        assert_eq!(decode(0, [7, 9, 9]), Ok(Request::Exit(7)));
        let write = Request::Write {
            ticket: 3,
            address: 5,
            length: 1024,
        };
        assert_eq!(decode(1, [3, 5, 1024]), Ok(write));
        assert_eq!(decode(2, [1, 1, 1]), Ok(Request::GiveWay));
        let sleep = Request::Sleep { ms: u64::MAX };
        assert_eq!(decode(3, [u64::MAX, 0, 0]), Ok(sleep));
        assert_eq!(decode(4, [256, 0, 0]), Ok(Request::Grow { pages: 256 }));
        let start = Request::Start {
            ticket: 1,
            limit: 2,
            chosen: 3,
        };
        assert_eq!(decode(5, [1, 2, 3]), Ok(start));
        assert_eq!(decode(6, [9, 0, 0]), Ok(Request::Wait { ticket: 9 }));
    }

    #[test]
    fn bad_requests_are_refused() {
        for number in [7, 8, 99, 1 << 32, u64::MAX] {
            assert_eq!(decode(number, [0, 0, 0]), Err(Refusal::NotARequest));
        }
        assert_eq!(decode(1, [0, 0, 1025]), Err(Refusal::TooBig));
        assert_eq!(decode(1, [0, 0, u64::MAX]), Err(Refusal::TooBig));
        for pages in [0, 257, u64::MAX] {
            assert_eq!(decode(4, [pages, 0, 0]), Err(Refusal::TooBig));
        }
        assert_eq!(Refusal::NotARequest.answer(), u64::MAX);
        assert_eq!(Refusal::NoMemory.answer() as i64, -5);
        assert_eq!(Refusal::NoRoom.answer() as i64, -7);
    }
}
