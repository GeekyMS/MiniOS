//! The Pi 3's two interrupt controllers: one per processor core (the timer)
//! and one for devices (the serial port).
use core::ptr::{read_volatile, write_volatile};

use super::chosen::PERIPHERALS;

const PENDING_BASIC: usize = PERIPHERALS + 0xb200;
const PENDING_1: usize = PERIPHERALS + 0xb204;
const PENDING_2: usize = PERIPHERALS + 0xb208;
const FIQ_CONTROL: usize = PERIPHERALS + 0xb20c;
const ENABLE_2: usize = PERIPHERALS + 0xb214;
const DISABLE_1: usize = PERIPHERALS + 0xb21c;
const DISABLE_2: usize = PERIPHERALS + 0xb220;
const DISABLE_BASIC: usize = PERIPHERALS + 0xb224;
/// The serial port is device interrupt 57.
const SERIAL: u32 = 1 << (57 - 32);

const CORE_0_TIMERS: usize = 0x4000_0040;
const CORE_0_MAILBOXES: usize = 0x4000_0050;
const CORE_0_SOURCE: usize = 0x4000_0060;
const TIMER: u32 = 1 << 1;
const DEVICES: u32 = 1 << 8;

pub struct Pending {
    pub timer: bool,
    pub serial: bool,
    pub unknown: bool,
}

fn read(reg: usize) -> u32 {
    // SAFETY: private, and only called with the aligned controller register
    // addresses above, which are valid on the board checked at boot.
    unsafe { read_volatile(reg as *const u32) }
}

fn write(reg: usize, value: u32) {
    // SAFETY: as in `read`. These only choose which interrupts arrive.
    unsafe { write_volatile(reg as *mut u32, value) }
}

/// Switches everything off, including what the firmware left on, then the
/// timer and the serial port on.
pub fn init() {
    write(FIQ_CONTROL, 0);
    for reg in [DISABLE_1, DISABLE_2, DISABLE_BASIC] {
        write(reg, u32::MAX);
    }
    write(CORE_0_MAILBOXES, 0);
    write(CORE_0_TIMERS, TIMER);
    write(ENABLE_2, SERIAL);
}

pub fn pending() -> Pending {
    let source = read(CORE_0_SOURCE);
    let mut pending = Pending {
        timer: source & TIMER != 0,
        serial: false,
        unknown: source & !(TIMER | DEVICES) != 0,
    };
    if source & DEVICES != 0 {
        let (one, two) = (read(PENDING_1), read(PENDING_2));
        pending.serial = two & SERIAL != 0;
        // Bits 0 to 7 of the basic register are its own devices; the rest
        // repeat the other two registers.
        pending.unknown |= one != 0 || two & !SERIAL != 0 || read(PENDING_BASIC) & 0xff != 0;
    }
    pending
}
