//! The PC's interrupt controllers: the processor's own (local APIC: the
//! timer) and the one for devices (I/O APIC: the serial port and the
//! keyboard). The two old
//! chips (8259) are moved out of the way and switched off.
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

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

/// The two lines the IOMMU's filter lets through (D132).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Line {
    Serial,
    Keyboard,
}

impl Line {
    fn number(self) -> u32 {
        match self {
            Line::Serial => SERIAL_LINE,
            Line::Keyboard => KEYBOARD_LINE,
        }
    }

    pub fn vector(self) -> u8 {
        match self {
            Line::Serial => SERIAL as u8,
            Line::Keyboard => KEYBOARD as u8,
        }
    }

    /// Its entry in the IOMMU's filter.
    pub fn filter_entry(self) -> u16 {
        match self {
            Line::Serial => 0,
            Line::Keyboard => 1,
        }
    }
}

/// Whether the lines go through the IOMMU's filter, and so are written in
/// its format.
static FILTERED: AtomicBool = AtomicBool::new(false);

/// The device controller's own number, by which the IOMMU knows it.
pub fn device_controller_id() -> u8 {
    ((device_register(0) >> 24) & 0xf) as u8
}

/// The processor's number, where interrupts are sent.
pub fn processor_id() -> u8 {
    (LOCAL_ID.read() >> 24) as u8
}

/// Writes a line's entry, on or off, in the format in force.
fn set_line(line: Line, on: bool) {
    let (low, high) = if FILTERED.load(Ordering::Relaxed) {
        let entry = crate::vtd_format::io_apic_line(line.filter_entry(), line.vector(), !on);
        (entry as u32, (entry >> 32) as u32)
    } else {
        let masked = if on { 0 } else { MASKED };
        (
            u32::from(line.vector()) | masked,
            u32::from(processor_id()) << 24,
        )
    };
    let n = line.number();
    // Off first, so that no half-written entry is ever live.
    set_device_register(0x10 + 2 * n, MASKED);
    set_device_register(0x11 + 2 * n, high);
    set_device_register(0x10 + 2 * n, low);
}

/// Switches both lines to the IOMMU filter's format (D132). Called once
/// the filter has their entries.
pub fn use_filter() {
    FILTERED.store(true, Ordering::Relaxed);
    for line in [Line::Serial, Line::Keyboard] {
        set_line(line, !LINE_HELD[line as usize].load(Ordering::Relaxed));
    }
}

/// Lines switched off for a flood (D132).
static LINE_HELD: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];

/// Switches a line off: its device is polled instead.
pub fn hold_line(line: Line) {
    LINE_HELD[line as usize].store(true, Ordering::Relaxed);
    set_line(line, false);
}

/// Switches a line back on.
pub fn release_line(line: Line) {
    LINE_HELD[line as usize].store(false, Ordering::Relaxed);
    set_line(line, true);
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
    for line in [Line::Serial, Line::Keyboard] {
        set_line(line, true);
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
