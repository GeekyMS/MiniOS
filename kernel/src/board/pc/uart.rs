//! The PC's first serial port (COM1, a 16550). Typed input needs
//! interrupts; sending works from the start.
use super::port;

const BASE: u16 = 0x3f8;
const DATA: u16 = BASE;
const ENABLE: u16 = BASE + 1;
const FIFO: u16 = BASE + 2;
const LINE: u16 = BASE + 3;
const MODEM: u16 = BASE + 4;
const STATUS: u16 = BASE + 5;

const HAS_INPUT: u8 = 1;
const LOST_INPUT: u8 = 1 << 1;
const GARBLED: u8 = (1 << 2) | (1 << 3) | (1 << 4);
const CAN_SEND: u8 = 1 << 5;
const ALL_SENT: u8 = 1 << 6;
const INPUT_INTERRUPT: u8 = 1;

/// How often to check a busy port before giving up, so that a stuck port,
/// or none at all, cannot hang the kernel.
const MAX_POLLS: u32 = 1_000_000;

fn wait_for(flag: u8) -> bool {
    (0..MAX_POLLS).any(|_| port::read(STATUS) & flag != 0)
}

/// 115200 baud, 8 bits, no parity, no interrupts yet.
pub fn init() {
    port::write(ENABLE, 0);
    port::write(LINE, 0x80); // the next two set the speed
    port::write(DATA, 1);
    port::write(ENABLE, 0);
    port::write(LINE, 0x03);
    port::write(FIFO, 0xc7); // on, emptied, interrupt at 14 bytes
    // Ready, and the line that carries its interrupt on a PC.
    port::write(MODEM, 0x0b);
}

/// Whether typing on the serial line reaches MiniOS (D122): in debug
/// builds, which the tests use, but not in release builds, where only the
/// keyboard does. Output always goes out.
const TAKES_INPUT: bool = cfg!(debug_assertions);

/// Starts listening. Each arrival raises an interrupt.
pub fn enable_input() {
    resume_input();
}

/// Stops the input interrupts, leaving what arrives in the port (or, in
/// QEMU, with the sender) until `resume_input`.
pub fn hold_input() {
    port::write(ENABLE, 0);
}

pub fn resume_input() {
    // WHY: off, then on. Its interrupt is an edge, so if input is already
    // waiting this makes a new one.
    port::write(ENABLE, 0);
    if TAKES_INPUT {
        port::write(ENABLE, INPUT_INTERRUPT);
    }
}

/// What one interrupt's worth of input contained.
pub enum Received {
    Byte(u8),
    /// Garbled on the line, so not usable.
    Bad,
    /// The port itself ran out of room and lost input before this byte.
    AfterLoss(u8),
}

/// Hands over what has arrived, at most `room` bytes.
pub fn receive(room: usize, mut take: impl FnMut(Received)) {
    // Bounded, so that constant input cannot keep us in the handler.
    for _ in 0..room.min(32) {
        let status = port::read(STATUS);
        if status & HAS_INPUT == 0 {
            return;
        }
        let byte = port::read(DATA);
        take(if status & GARBLED != 0 {
            Received::Bad
        } else if status & LOST_INPUT != 0 {
            Received::AfterLoss(byte)
        } else {
            Received::Byte(byte)
        });
    }
    // Some is left: ask for another interrupt (see `resume_input`).
    if room > 0 && port::read(STATUS) & HAS_INPUT != 0 {
        resume_input();
    }
}

/// Sends one byte, or drops it if the port is stuck.
pub fn send(byte: u8) {
    if wait_for(CAN_SEND) {
        port::write(DATA, byte);
    }
}

/// Waits until everything has been sent.
pub fn flush() {
    wait_for(ALL_SENT);
}

/// Reads an address where nothing is mapped.
#[cfg(feature = "test-bad-address")]
pub fn touch_nothing() {
    super::mmio::Register::at(0x9000_0000).read();
}
