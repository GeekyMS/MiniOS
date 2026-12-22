//! What the commands share.
#![no_std]
#![forbid(unsafe_code)]

use minios_user as sys;

/// Every command's tickets, as the shell hands them over: its print
/// ticket, then the one thing its line named, if any (D95).
pub const PRINT: u64 = 0;
pub const GIVEN: u64 = 1;

pub fn say(text: &[u8]) {
    let _ = sys::write(PRINT, text);
}
