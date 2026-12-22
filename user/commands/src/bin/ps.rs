//! Lists the running programs through the program list ticket (D97): name,
//! state, memory and processor time, never an address.
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use commands::{GIVEN, say};
use minios_user::{self as sys, line::Line};

minios_user::main!(main);

fn main() -> u64 {
    say(b"  NO  NAME            STATE     MEMORY       CPU");
    let mut index = 0;
    loop {
        match sys::list_programs(GIVEN, index) {
            Ok(Some(p)) => {
                let mut l = Line::new();
                l.number(u64::from(p.number), 4).add(b"  ");
                let name = p.name();
                l.add(name.get(..14).unwrap_or(name)).pad(22);
                l.add(if p.ending { b"ending" } else { b"running" }).pad(28);
                l.number(u64::from(p.limit_kb), 6).add(b" KB");
                l.number(u64::from(p.cpu_ms), 7).add(b" ms");
                say(l.as_bytes());
                index += 1;
            }
            Ok(None) => return 0,
            Err(_) => {
                say(b"no program list ticket");
                return 1;
            }
        }
    }
}
