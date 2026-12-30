//! The PC's interrupt controllers: the processor's own (local APIC: the
//! timer) and the one for devices (I/O APIC: the serial port and the
//! keyboard). The two old
//! chips (8259) are moved out of the way and switched off.
use core::sync::atomic::{AtomicU64, Ordering};

use super::mmio::Register;
use super::port;

pub const LOCAL: usize = 0xfee0_0000;
pub const DEVICES: usize = 0xfec0_0000;

const LOCAL_ID: Register = Register::at(LOCAL + 0x20);
const PRIORITY: Register = Register::at(LOCAL + 0x80);
const DONE: Register = Register::at(LOCAL + 0xb0);
const SPURIOUS: Register = Register::at(LOCAL + 0xf0);
/// Performance counters, temperature, the two pins, errors.
const LOCAL_SOURCES: [Register; 4] = [
    Register::at(LOCAL + 0x340),
    Register::at(LOCAL + 0x330),
    Register::at(LOCAL + 0x350),
    Register::at(LOCAL + 0x370),
];
const MASKED: u32 = 1 << 16;

const SELECT: Register = Register::at(DEVICES);
const WINDOW: Register = Register::at(DEVICES + 0x10);

pub const TIMER: u64 = 32;
const SERIAL: u64 = 33;
const KEYBOARD: u64 = 34;
/// False alarms: the old chips' (after moving them to 32 to 47), and the
/// local controller's.
const FALSE_ALARMS: [u64; 3] = [39, 47, 255];
/// The serial port's and the keyboard's lines on the device controller.
const SERIAL_LINE: u32 = 4;
const KEYBOARD_LINE: u32 = 1;

pub struct Pending {
    pub timer: bool,
    pub serial: bool,
    pub keyboard: bool,
    pub unknown: bool,
}

/// The vector of the interrupt being handled.
static CURRENT: AtomicU64 = AtomicU64::new(0);

fn device_register(index: u32) -> u32 {
    SELECT.write(index);
    WINDOW.read()
}

fn set_device_register(index: u32, value: u32) {
    SELECT.write(index);
    WINDOW.write(value);
}

/// Switches everything off, including what the firmware left on, then the
/// timer (`clock`) and the serial port on.
pub fn init() {
    // The old chips: moved to 32 to 47 so that a false alarm cannot look
    // like an exception, then every line masked.
    for (command, data, start, wiring) in [(0x20, 0x21, 0x20, 4), (0xa0, 0xa1, 0x28, 2)] {
        port::write(command, 0x11);
        port::write(data, start);
        port::write(data, wiring);
        port::write(data, 0x01);
        port::write(data, 0xff);
    }
    // The local one: on, with its false alarms at 255.
    SPURIOUS.write(0x100 | 0xff);
    PRIORITY.write(0);
    for source in LOCAL_SOURCES {
        // The second pin brings hardware alarms (NMI), which stay on.
        if source.read() & (0b111 << 8) != 0b100 << 8 {
            source.write(MASKED);
        }
    }
    // The device controller: every line off, then the serial port to us.
    let lines = (device_register(1) >> 16) & 0xff;
    for line in 0..=lines {
        set_device_register(0x10 + 2 * line, MASKED);
        set_device_register(0x11 + 2 * line, 0);
    }
    let me = LOCAL_ID.read() >> 24;
    for (line, vector) in [(SERIAL_LINE, SERIAL), (KEYBOARD_LINE, KEYBOARD)] {
        set_device_register(0x11 + 2 * line, me << 24);
        set_device_register(0x10 + 2 * line, vector as u32);
    }
}

/// Called first for every interrupt.
pub fn arrived(vector: u64) {
    CURRENT.store(vector, Ordering::Relaxed);
    // WHY: said at once, not at the end. Handling may switch threads, and
    // the controller holds back the next timer interrupt until it hears it.
    if !FALSE_ALARMS.contains(&vector) {
        DONE.write(0);
    }
}

pub fn pending() -> Pending {
    let vector = CURRENT.load(Ordering::Relaxed);
    Pending {
        timer: vector == TIMER,
        serial: vector == SERIAL,
        keyboard: vector == KEYBOARD,
        unknown: ![TIMER, SERIAL, KEYBOARD].contains(&vector) && !FALSE_ALARMS.contains(&vector),
    }
}
