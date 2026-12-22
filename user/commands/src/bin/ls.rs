//! Lists the one folder it was given (D95).
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use commands::{GIVEN, say};
use minios_user::fs;
use minios_user::line::Line;

minios_user::main!(main);

fn main() -> u64 {
    let mut shown = 0;
    for index in 0.. {
        let mut name = [0; 12];
        match fs::list(GIVEN, index, &mut name) {
            Ok(Some((found, length))) => {
                let mut l = Line::new();
                l.add(&name[..length]);
                if found.folder {
                    l.add(b"/");
                } else {
                    l.pad(14).number(u64::from(found.size), 8).add(b" bytes");
                }
                say(l.as_bytes());
                shown += 1;
            }
            Ok(None) => break,
            Err(_) => {
                say(b"cannot read this folder");
                return 1;
            }
        }
    }
    if shown == 0 {
        say(b"(empty)");
    }
    0
}
