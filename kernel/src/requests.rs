//! The requests a program can make, read from its registers. On the Pi:
//! the number in x8, the arguments in x0 to x4, the answer back in x0 (and
//! x1 for the requests with two answers). On a PC (D120): the number in
//! rax, the arguments in rdi, rsi, rdx, rcx and r8, the answer in rax (and
//! rdx).
//! Anything that needs permission names the ticket for it (D66).
use crate::layout::MAX_EXTRA;
use crate::paging::PAGE;

/// The most bytes one write may show.
pub const MAX_WRITE: usize = 1024;
/// The longest message between programs, each way (D88).
pub const MAX_MESSAGE: usize = 1024;
/// The most typed keys one read hands over.
pub const MAX_KEYS: usize = 256;
/// The longest description of one program in the list (D97).
pub const MAX_ENTRY: usize = 64;
/// What a reply passes when it hands over no ticket.
const NO_TICKET: u64 = u64::MAX;
/// The longest text line a program can be started with (D100).
pub const MAX_TEXT: usize = 256;
/// Where `StartWith` keeps the text's length: above every address a program
/// can have.
const TEXT_LENGTH_SHIFT: u32 = 48;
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
    /// Send a message through a talk ticket and wait for the answer, which
    /// replaces it (D80). `room` is how much the buffer can take. Waits at
    /// most `ms` for the answer, `u64::MAX` for ever (D106).
    Call {
        ticket: u64,
        address: u64,
        length: u64,
        room: u64,
        ms: u64,
    },
    /// Wait for a message through a serve ticket.
    Receive {
        ticket: u64,
        address: u64,
        room: u64,
    },
    /// Answer the last message received, maybe with a new talk ticket
    /// stamped `give` (D87).
    Reply {
        ticket: u64,
        address: u64,
        length: u64,
        give: Option<u64>,
    },
    /// Give up a ticket.
    Drop {
        ticket: u64,
    },
    /// Read a block of the memory disk (D84).
    ReadBlock {
        ticket: u64,
        block: u64,
        address: u64,
    },
    /// Like `Start`, also handing the new program a line of text (D100).
    StartWith {
        ticket: u64,
        limit: u64,
        chosen: u64,
        text: u64,
        length: u64,
    },
    /// Copy the text it was started with.
    Text {
        address: u64,
        room: u64,
    },
    /// Read typed keys through the keyboard ticket, waiting at most `ms`
    /// for the first (D94).
    ReadKeys {
        ticket: u64,
        address: u64,
        room: u64,
        ms: u64,
    },
    /// Show text untagged, through the keyboard ticket: the shell's echo
    /// and prompt (D94).
    Show {
        ticket: u64,
        address: u64,
        length: u64,
    },
    /// Stop a program this one started, at once (D98).
    Stop {
        ticket: u64,
    },
    /// Like `Wait`, but answers at once, 3 if it is still running.
    Check {
        ticket: u64,
    },
    /// Describe the running program at `index`, through a program list
    /// ticket (D97).
    ListPrograms {
        ticket: u64,
        index: u64,
        address: u64,
        room: u64,
    },
}

impl Request {
    /// Whether the answer also uses x1.
    pub fn answers_twice(&self) -> bool {
        matches!(
            self,
            Request::Wait { .. }
                | Request::Check { .. }
                | Request::Call { .. }
                | Request::Receive { .. }
                | Request::ReadBlock { .. }
        )
    }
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
    /// Nobody serves the talking point any more (D86).
    NoServer = 8,
    /// An answer with no message waiting for it.
    NoCaller = 9,
    /// The disk did not deliver the block, or is not there (D91).
    DiskFailed = 10,
    /// No answer came within the time the caller gave (D106).
    TimedOut = 11,
}

impl Refusal {
    pub fn answer(self) -> u64 {
        (self as u64).wrapping_neg()
    }
}

/// What `Show` may put on the screen untagged: printable text, new lines
/// and backspace. Anything else could be a control sequence for the
/// terminal, so it becomes `?`.
// Used by the kernel's own code, which the Mac does not build.
#[cfg_attr(not(target_os = "none"), allow(dead_code))]
pub fn shown(byte: u8) -> u8 {
    match byte {
        b' '..=b'~' | b'\n' | 0x08 => byte,
        _ => b'?',
    }
}

pub fn decode(number: u64, arguments: [u64; 5]) -> Result<Request, Refusal> {
    let [a, b, c, d, e] = arguments;
    let message = MAX_MESSAGE as u64;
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
        7 if c > message => Err(Refusal::TooBig),
        7 => Ok(Request::Call {
            ticket: a,
            address: b,
            length: c,
            room: d.min(message),
            ms: e,
        }),
        8 => Ok(Request::Receive {
            ticket: a,
            address: b,
            room: c.min(message),
        }),
        9 if c > message => Err(Refusal::TooBig),
        9 => Ok(Request::Reply {
            ticket: a,
            address: b,
            length: c,
            give: (d != NO_TICKET).then_some(d),
        }),
        10 => Ok(Request::Drop { ticket: a }),
        11 => Ok(Request::ReadBlock {
            ticket: a,
            block: b,
            address: c,
        }),
        12 if d >> TEXT_LENGTH_SHIFT > MAX_TEXT as u64 => Err(Refusal::TooBig),
        12 => Ok(Request::StartWith {
            ticket: a,
            limit: b,
            chosen: c,
            text: d & ((1 << TEXT_LENGTH_SHIFT) - 1),
            length: d >> TEXT_LENGTH_SHIFT,
        }),
        13 => Ok(Request::Text {
            address: a,
            room: b.min(MAX_TEXT as u64),
        }),
        14 => Ok(Request::ReadKeys {
            ticket: a,
            address: b,
            room: c.min(MAX_KEYS as u64),
            ms: d,
        }),
        15 if c > MAX_WRITE as u64 => Err(Refusal::TooBig),
        15 => Ok(Request::Show {
            ticket: a,
            address: b,
            length: c,
        }),
        16 => Ok(Request::Stop { ticket: a }),
        17 => Ok(Request::Check { ticket: a }),
        18 => Ok(Request::ListPrograms {
            ticket: a,
            index: b,
            address: c,
            room: d.min(MAX_ENTRY as u64),
        }),
        _ => Err(Refusal::NotARequest),
    }
}

const _: () = assert!(MAX_GROW_PAGES as usize * PAGE <= MAX_EXTRA);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_decode() {
        assert_eq!(decode(0, [7, 9, 9, 9, 0]), Ok(Request::Exit(7)));
        let write = Request::Write {
            ticket: 3,
            address: 5,
            length: 1024,
        };
        assert_eq!(decode(1, [3, 5, 1024, 0, 0]), Ok(write));
        assert_eq!(decode(2, [1, 1, 1, 0, 0]), Ok(Request::GiveWay));
        let sleep = Request::Sleep { ms: u64::MAX };
        assert_eq!(decode(3, [u64::MAX, 0, 0, 0, 0]), Ok(sleep));
        assert_eq!(
            decode(4, [256, 0, 0, 0, 0]),
            Ok(Request::Grow { pages: 256 })
        );
        let start = Request::Start {
            ticket: 1,
            limit: 2,
            chosen: 3,
        };
        assert_eq!(decode(5, [1, 2, 3, 0, 0]), Ok(start));
        assert_eq!(decode(6, [9, 0, 0, 0, 0]), Ok(Request::Wait { ticket: 9 }));
    }

    #[test]
    fn bad_requests_are_refused() {
        for number in [19, 20, 99, 1 << 32, u64::MAX] {
            assert_eq!(decode(number, [0, 0, 0, 0, 0]), Err(Refusal::NotARequest));
        }
        assert_eq!(decode(1, [0, 0, 1025, 0, 0]), Err(Refusal::TooBig));
        assert_eq!(decode(1, [0, 0, u64::MAX, 0, 0]), Err(Refusal::TooBig));
        for pages in [0, 257, u64::MAX] {
            assert_eq!(decode(4, [pages, 0, 0, 0, 0]), Err(Refusal::TooBig));
        }
        assert_eq!(Refusal::NotARequest.answer(), u64::MAX);
        assert_eq!(Refusal::NoMemory.answer() as i64, -5);
        assert_eq!(Refusal::NoRoom.answer() as i64, -7);
        assert_eq!(Refusal::TimedOut.answer() as i64, -11);
        assert_eq!(decode(7, [0, 0, 1025, 0, 0]), Err(Refusal::TooBig));
        assert_eq!(decode(9, [0, 0, u64::MAX, 0, 0]), Err(Refusal::TooBig));
    }

    #[test]
    fn talking_requests_decode() {
        let call = Request::Call {
            ticket: 1,
            address: 2,
            length: 1024,
            room: 1024,
            ms: 7,
        };
        assert_eq!(
            decode(7, [1, 2, 1024, u64::MAX, 7]),
            Ok(call),
            "room is capped"
        );
        let receive = Request::Receive {
            ticket: 1,
            address: 2,
            room: 5,
        };
        assert_eq!(decode(8, [1, 2, 5, 0, 0]), Ok(receive));
        let reply = |give| Request::Reply {
            ticket: 1,
            address: 2,
            length: 3,
            give,
        };
        assert_eq!(decode(9, [1, 2, 3, u64::MAX, 0]), Ok(reply(None)));
        assert_eq!(decode(9, [1, 2, 3, 0, 0]), Ok(reply(Some(0))));
        assert_eq!(decode(10, [4, 0, 0, 0, 0]), Ok(Request::Drop { ticket: 4 }));
        let read = Request::ReadBlock {
            ticket: 1,
            block: 2,
            address: 3,
        };
        assert_eq!(decode(11, [1, 2, 3, 0, 0]), Ok(read));
        assert!(read.answers_twice() && !Request::Drop { ticket: 0 }.answers_twice());
    }

    #[test]
    fn shown_text_cannot_carry_control_sequences() {
        for byte in 0..=255u8 {
            let out = shown(byte);
            let safe = (b' '..=b'~').contains(&out) || out == b'\n' || out == 0x08;
            assert!(safe, "{byte:#x}");
            assert_ne!(out, 0x1b);
        }
        assert_eq!(shown(b'a'), b'a');
        assert_eq!(shown(0x1b), b'?');
        assert_eq!(shown(b'\r'), b'?', "no going back over a line");
        assert_eq!(shown(0x9b), b'?', "the one-byte form of ESC [");
    }

    #[test]
    fn shell_requests_decode() {
        let start = |text, length| Request::StartWith {
            ticket: 1,
            limit: 2,
            chosen: 3,
            text,
            length,
        };
        assert_eq!(decode(12, [1, 2, 3, 0x1234, 0]), Ok(start(0x1234, 0)));
        let full = 256 << 48 | 0xffff_ffff_ffff;
        assert_eq!(
            decode(12, [1, 2, 3, full, 0]),
            Ok(start(0xffff_ffff_ffff, 256))
        );
        for too_long in [257 << 48, u64::MAX, 1 << 63] {
            assert_eq!(decode(12, [1, 2, 3, too_long, 0]), Err(Refusal::TooBig));
        }
        let text = Request::Text {
            address: 5,
            room: 256,
        };
        assert_eq!(
            decode(13, [5, u64::MAX, 0, 0, 0]),
            Ok(text),
            "room is capped"
        );
        let keys = Request::ReadKeys {
            ticket: 1,
            address: 2,
            room: 256,
            ms: u64::MAX,
        };
        assert_eq!(decode(14, [1, 2, 9999, u64::MAX, 0]), Ok(keys));
        assert_eq!(decode(15, [1, 2, 1025, 0, 0]), Err(Refusal::TooBig));
        assert_eq!(decode(16, [4, 0, 0, 0, 0]), Ok(Request::Stop { ticket: 4 }));
        let check = Request::Check { ticket: 4 };
        assert_eq!(decode(17, [4, 0, 0, 0, 0]), Ok(check));
        assert!(check.answers_twice());
        let list = Request::ListPrograms {
            ticket: 1,
            index: 2,
            address: 3,
            room: 64,
        };
        assert_eq!(decode(18, [1, 2, 3, 1000, 0]), Ok(list));
    }
}
