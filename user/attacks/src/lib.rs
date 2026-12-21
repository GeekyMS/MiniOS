//! What the hostile test programs share: any request with any arguments,
//! and a way to report which check failed.
#![no_std]

#[repr(C)]
struct Answer {
    first: u64,
    second: u64,
}

unsafe extern "C" {
    /// Defined by the runtime.
    fn minios_request(a: u64, b: u64, c: u64, d: u64, number: u64) -> Answer;
}

/// Any request, with any arguments, as an attacker would make it.
pub fn raw(number: u64, a: u64, b: u64, c: u64, d: u64) -> Result<(u64, u64), u64> {
    // SAFETY: not safe at all: the arguments may make the kernel write
    // anywhere this program could. Hostile programs want exactly that.
    let answer = unsafe { minios_request(a, b, c, d, number) };
    if (answer.first as i64) < 0 {
        Err(answer.first.wrapping_neg())
    } else {
        Ok((answer.first, answer.second))
    }
}

/// Checks in order: the program exits with the number of the first that
/// fails, so the test says which.
pub struct Checks(pub u64);

impl Checks {
    pub fn expect(&mut self, ok: bool) -> Result<(), u64> {
        self.0 += 1;
        if ok { Ok(()) } else { Err(self.0) }
    }
}
