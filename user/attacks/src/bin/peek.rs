//! Aims at another program's memory (C1). Its text is `r` or `w` and an
//! address in hexadecimal: it reads or writes there. In its own memory
//! nothing is there, so it should be ended before it can report. Exits 1
//! if it read the other program's secret, 0 otherwise.
#![no_std]
#![no_main]

use minios_user::{self as sys, MAX_TEXT};

const SECRET: u64 = 0x5ec2_e7c1_a1d0_0d1e;

minios_user::main!(main);

fn main() -> u64 {
    let mut text = [0; MAX_TEXT];
    let n = sys::text(&mut text);
    let Some((&how, digits)) = text[..n].split_first() else {
        return 3;
    };
    let mut address = 0usize;
    for &d in digits.iter().skip(1) {
        let Some(v) = (d as char).to_digit(16) else {
            return 4;
        };
        address = address << 4 | v as usize;
    }
    let place = core::hint::black_box(core::ptr::with_exposed_provenance_mut::<u64>(address));
    match how {
        // SAFETY: none. Reaching another program's memory is the point.
        b'r' => u64::from(unsafe { place.read_volatile() } == SECRET),
        // SAFETY: as above.
        _ => {
            unsafe { place.write_volatile(!SECRET) };
            0
        }
    }
}
