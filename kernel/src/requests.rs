//! The requests a program can make, read from its registers: the number in
//! x8, the arguments in x0 and x1, the answer back in x0.
use crate::layout::MAX_EXTRA;
use crate::paging::PAGE;

/// The most bytes one write may show.
pub const MAX_WRITE: usize = 1024;
/// The most pages one request for memory may add.
pub const MAX_GROW_PAGES: u64 = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Exit(u64),
    Write { address: u64, length: u64 },
    GiveWay,
    Sleep { ms: u64 },
    Grow { pages: u64 },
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
}

impl Refusal {
    pub fn answer(self) -> u64 {
        (self as u64).wrapping_neg()
    }
}

pub fn decode(number: u64, arguments: [u64; 2]) -> Result<Request, Refusal> {
    let [a, b] = arguments;
    match number {
        0 => Ok(Request::Exit(a)),
        1 if b > MAX_WRITE as u64 => Err(Refusal::TooBig),
        1 => Ok(Request::Write {
            address: a,
            length: b,
        }),
        2 => Ok(Request::GiveWay),
        3 => Ok(Request::Sleep { ms: a }),
        4 if a == 0 || a > MAX_GROW_PAGES => Err(Refusal::TooBig),
        4 => Ok(Request::Grow { pages: a }),
        _ => Err(Refusal::NotARequest),
    }
}

const _: () = assert!(MAX_GROW_PAGES as usize * PAGE <= MAX_EXTRA);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_decode() {
        assert_eq!(decode(0, [7, 9]), Ok(Request::Exit(7)));
        assert_eq!(
            decode(1, [5, 1024]),
            Ok(Request::Write {
                address: 5,
                length: 1024
            })
        );
        assert_eq!(decode(2, [1, 1]), Ok(Request::GiveWay));
        assert_eq!(
            decode(3, [u64::MAX, 0]),
            Ok(Request::Sleep { ms: u64::MAX })
        );
        assert_eq!(decode(4, [256, 0]), Ok(Request::Grow { pages: 256 }));
    }

    #[test]
    fn bad_requests_are_refused() {
        for number in [5, 8, 99, 1 << 32, u64::MAX] {
            assert_eq!(decode(number, [0, 0]), Err(Refusal::NotARequest));
        }
        assert_eq!(decode(1, [0, 1025]), Err(Refusal::TooBig));
        assert_eq!(decode(1, [0, u64::MAX]), Err(Refusal::TooBig));
        for pages in [0, 257, u64::MAX] {
            assert_eq!(decode(4, [pages, 0]), Err(Refusal::TooBig));
        }
        assert_eq!(Refusal::NotARequest.answer(), u64::MAX);
        assert_eq!(Refusal::NoMemory.answer() as i64, -5);
    }
}
