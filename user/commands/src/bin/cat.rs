//! Shows the one file it was given (D95), a line at a time.
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use commands::{GIVEN, say};
use minios_user::fs;

minios_user::main!(main);

/// The longest line shown as one; longer ones are split.
const WIDTH: usize = 1000;

fn main() -> u64 {
    let mut line = [0; WIDTH];
    let mut length = 0;
    let mut chunk = [0; fs::MAX_READ];
    let mut place: u32 = 0;
    loop {
        let n = match fs::read(GIVEN, place, &mut chunk) {
            Ok(n) => n,
            Err(_) => {
                say(b"cannot read this file");
                return 1;
            }
        };
        for &b in &chunk[..n] {
            if b == b'\n' || length == WIDTH {
                // An empty write shows nothing, so an empty line is a space.
                say(if length == 0 { b" " } else { &line[..length] });
                length = 0;
            }
            if b != b'\n' {
                line[length] = b;
                length += 1;
            }
        }
        if n < chunk.len() {
            break;
        }
        place = place.saturating_add(n as u32);
    }
    if length > 0 {
        say(&line[..length]);
    }
    0
}
