//! The files demo, part one. Holds a ticket for the whole disk, lists it,
//! then starts `reader` with a ticket for the DOCS folder only (D87).
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use minios_user::{self as sys, Ended, fs};

/// Its tickets, as the kernel hands them over.
const PRINT: u64 = 0;
const DISK: u64 = 1;
const START_READER: u64 = 2;

minios_user::main!(main);

fn say(parts: &[&[u8]]) {
    let mut line = [0; 128];
    let mut n = 0;
    for part in parts {
        let part = &part[..part.len().min(line.len() - n)];
        line[n..n + part.len()].copy_from_slice(part);
        n += part.len();
    }
    let _ = sys::write(PRINT, &line[..n]);
}

fn main() -> u64 {
    let mut listing = [0; 100];
    let mut n = 0;
    for index in 0.. {
        let mut name = [0; 12];
        match fs::list(DISK, index, &mut name) {
            Ok(Some((_, length))) => {
                if n > 0 {
                    listing[n..n + 2].copy_from_slice(b", ");
                    n += 2;
                }
                if n + length > listing.len() {
                    break;
                }
                listing[n..n + length].copy_from_slice(&name[..length]);
                n += length;
            }
            Ok(None) => break,
            Err(_) => return 1,
        }
    }
    say(&[b"the disk holds: ", &listing[..n]]);
    let Ok((docs, _)) = fs::open(DISK, b"DOCS") else {
        return 2;
    };
    say(&[b"starting reader with the DOCS folder only"]);
    let Ok(reader) = sys::start(START_READER, 128 << 10, 1 << PRINT | 1 << docs) else {
        return 3;
    };
    match sys::wait(reader) {
        Ok(Ended::Exited(0)) => 0,
        _ => 4,
    }
}
