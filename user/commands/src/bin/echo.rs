//! Shows the text it was started with: the rest of its command line.
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use commands::say;
use minios_user::{self as sys, MAX_TEXT};

minios_user::main!(main);

fn main() -> u64 {
    let mut text = [0; MAX_TEXT];
    let n = sys::text(&mut text);
    // An empty write shows nothing.
    say(if n == 0 { b" " } else { &text[..n] });
    0
}
