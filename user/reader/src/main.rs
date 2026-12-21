//! The files demo, part two. Holds a ticket for one folder: reads a file in
//! it, and tries to get out of it.
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use minios_user::{self as sys, fs};

/// Its tickets, as its starter hands them over.
const PRINT: u64 = 0;
const FOLDER: u64 = 1;

minios_user::main!(main);

fn say(text: &[u8]) {
    let _ = sys::write(PRINT, text);
}

fn main() -> u64 {
    let Ok((note, found)) = fs::open(FOLDER, b"NOTE.TXT") else {
        return 1;
    };
    let mut text = [0; 200];
    let Ok(n) = fs::read(note, 0, &mut text) else {
        return 2;
    };
    if n != found.size as usize {
        return 3;
    }
    say(b"NOTE.TXT says:");
    say(&text[..n]);
    match fs::open(FOLDER, b"../SECRET/KEY.TXT") {
        Err(fs::Error::Fs(fs::BAD_PATH)) => say(b"../SECRET/KEY.TXT: refused, cannot climb out"),
        _ => return 4,
    }
    match fs::open(FOLDER, b"SECRET/KEY.TXT") {
        Err(fs::Error::Fs(fs::NOT_FOUND)) => say(b"SECRET/KEY.TXT: not found from here"),
        _ => return 5,
    }
    0
}
