//! Test builds only: looks through all memory in use for a marker typed by
//! the test, and says when it appears and when it is gone. Typed keys may
//! be a password, so once the shell has dropped a line, no copy may be left
//! anywhere: not in the input buffer, a kernel stack, the heap or the
//! shell's own memory. On a PC it also says when an input line floods
//! (D132).
use crate::arch::memory;
use crate::console::println;
use crate::threads;

/// The marker the test types, `PW7351QX`, kept scrambled so that this
/// code holds no copy of it in a form the scan could find.
const KEY: u64 = 0x5a5a_5a5a_5a5a_5a5a;
const SCRAMBLED: u64 = u64::from_be_bytes(*b"PW7351QX") ^ KEY;

pub fn start() {
    if let Err(why) = threads::spawn("keyscan", 0, scan, 0) {
        panic!("cannot start the key scan: {why:?}");
    }
}

fn scan(_: usize) {
    // What the last pass found; nothing before the first.
    let mut was: Option<Option<&str>> = None;
    #[cfg(target_arch = "x86_64")]
    let mut floods = 0;
    loop {
        // An input line switched to polling for a flood (D132): said here,
        // as the interrupt handler itself must not print.
        #[cfg(target_arch = "x86_64")]
        if crate::interrupts::floods() != floods {
            floods = crate::interrupts::floods();
            println!("input: {floods} flood(s) so far, each polled until quiet");
        }
        // The last 8 bytes seen, as a number.
        let mut window = 0u64;
        let found = memory::find_in_memory(&mut |byte| {
            window = window << 8 | u64::from(byte);
            window ^ KEY == SCRAMBLED
        });
        window = 0;
        core::hint::black_box(window);
        if was != Some(found) {
            match found {
                Some(place) => println!("key scan: found in {place}"),
                None => println!("key scan: clean"),
            }
            was = Some(found);
        }
        threads::sleep_ms(300);
    }
}
