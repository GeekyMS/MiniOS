//! The Pi 3's two interrupt controllers: one per processor core (the timer)
//! and one for devices (the serial port).
use super::chosen::PERIPHERALS;
use super::mmio::Register;

const PENDING_BASIC: Register = Register::at(PERIPHERALS + 0xb200);
const PENDING_1: Register = Register::at(PERIPHERALS + 0xb204);
const PENDING_2: Register = Register::at(PERIPHERALS + 0xb208);
const FIQ_CONTROL: Register = Register::at(PERIPHERALS + 0xb20c);
const ENABLE_2: Register = Register::at(PERIPHERALS + 0xb214);
const DISABLE_1: Register = Register::at(PERIPHERALS + 0xb21c);
const DISABLE_2: Register = Register::at(PERIPHERALS + 0xb220);
const DISABLE_BASIC: Register = Register::at(PERIPHERALS + 0xb224);
/// The serial port is device interrupt 57.
const SERIAL: u32 = 1 << (57 - 32);

const CORE_0_TIMERS: Register = Register::at(0x4000_0040);
const CORE_0_MAILBOXES: Register = Register::at(0x4000_0050);
const CORE_0_SOURCE: Register = Register::at(0x4000_0060);
const TIMER: u32 = 1 << 1;
const DEVICES: u32 = 1 << 8;

pub struct Pending {
    pub timer: bool,
    pub serial: bool,
    pub unknown: bool,
}

/// Switches everything off, including what the firmware left on, then the
/// timer and the serial port on.
pub fn init() {
    FIQ_CONTROL.write(0);
    for reg in [DISABLE_1, DISABLE_2, DISABLE_BASIC] {
        reg.write(u32::MAX);
    }
    CORE_0_MAILBOXES.write(0);
    CORE_0_TIMERS.write(TIMER);
    ENABLE_2.write(SERIAL);
}

pub fn pending() -> Pending {
    let source = CORE_0_SOURCE.read();
    let mut pending = Pending {
        timer: source & TIMER != 0,
        serial: false,
        unknown: source & !(TIMER | DEVICES) != 0,
    };
    if source & DEVICES != 0 {
        let (one, two) = (PENDING_1.read(), PENDING_2.read());
        pending.serial = two & SERIAL != 0;
        // Bits 0 to 7 of the basic register are its own devices; the rest
        // repeat the other two registers.
        pending.unknown |= one != 0 || two & !SERIAL != 0 || PENDING_BASIC.read() & 0xff != 0;
    }
    pending
}
