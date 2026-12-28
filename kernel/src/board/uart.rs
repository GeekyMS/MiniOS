//! The PL011 serial port on GPIO pins 14 and 15. Input needs interrupts, so
//! it is on only where those are supported (D54).
use super::chosen::PERIPHERALS;
use super::mmio::Register;

const GPFSEL1: Register = Register::at(PERIPHERALS + 0x20_0004);
const UART: usize = PERIPHERALS + 0x20_1000;
const DR: Register = Register::at(UART);
const FR: Register = Register::at(UART + 0x18);
const IBRD: Register = Register::at(UART + 0x24);
const FBRD: Register = Register::at(UART + 0x28);
const LCRH: Register = Register::at(UART + 0x2c);
const CR: Register = Register::at(UART + 0x30);
#[cfg(not(feature = "pi4"))]
const FR_RX_EMPTY: u32 = 1 << 4;
const IMSC: Register = Register::at(UART + 0x38);
const ICR: Register = Register::at(UART + 0x44);

const FR_BUSY: u32 = 1 << 3;
const FR_TX_FULL: u32 = 1 << 5;

/// How often to check a busy port before giving up, so that a stuck port
/// cannot hang the kernel.
const MAX_POLLS: u32 = 1_000_000;

fn wait_while(flag: u32) -> bool {
    (0..MAX_POLLS).any(|_| FR.read() & flag == 0)
}

/// 115200 baud, 8 bits, no parity, assuming the firmware's default 48 MHz
/// UART clock.
pub fn init() {
    wait_while(FR_BUSY);
    CR.write(0);
    // Pins 14 and 15 to function ALT0 (0b100), the PL011.
    let pins = GPFSEL1.read() & !(0o77 << 12);
    GPFSEL1.write(pins | (0o44 << 12));
    IMSC.write(0);
    ICR.write(0x7ff);
    IBRD.write(26);
    FBRD.write(3);
    LCRH.write((0b11 << 5) | (1 << 4)); // 8 bits, FIFO on
    CR.write((1 << 8) | 1); // transmit only
}

/// Starts listening. Each arrival raises an interrupt.
#[cfg(not(feature = "pi4"))]
pub fn enable_input() {
    const GPPUD: Register = Register::at(PERIPHERALS + 0x20_0094);
    const GPPUDCLK0: Register = Register::at(PERIPHERALS + 0x20_0098);
    // Pull the input pin up, so that an unconnected cable does not look like
    // endless input. The delays (at least 150 cycles) are the hardware's.
    GPPUD.write(2);
    pause();
    GPPUDCLK0.write(1 << 15);
    pause();
    GPPUD.write(0);
    GPPUDCLK0.write(0);

    resume_input(); // data waiting, or line gone quiet
    CR.write((1 << 9) | (1 << 8) | 1);
}

/// Stops the input interrupts, leaving what arrives in the port (or, in
/// QEMU, with the sender) until `resume_input`.
#[cfg(not(feature = "pi4"))]
pub fn hold_input() {
    IMSC.write(0);
}

#[cfg(not(feature = "pi4"))]
pub fn resume_input() {
    IMSC.write((1 << 4) | (1 << 6));
}

#[cfg(not(feature = "pi4"))]
fn pause() {
    for _ in 0..200 {
        FR.read();
    }
}

/// What one interrupt's worth of input contained.
#[cfg(not(feature = "pi4"))]
pub enum Received {
    Byte(u8),
    /// Garbled on the line, so not usable.
    Bad,
    /// The port itself ran out of room and lost input before this byte.
    AfterLoss(u8),
}

/// Hands over what has arrived, at most `room` bytes.
#[cfg(not(feature = "pi4"))]
pub fn receive(room: usize, mut take: impl FnMut(Received)) {
    // Bounded, so that constant input cannot keep us in the handler. If some
    // is left the port raises the interrupt again.
    for _ in 0..room.min(32) {
        if FR.read() & FR_RX_EMPTY != 0 {
            break;
        }
        let word = DR.read();
        let byte = word as u8;
        take(match (word >> 8) & 0xf {
            0 => Received::Byte(byte),
            8 => Received::AfterLoss(byte),
            _ => Received::Bad,
        });
    }
    ICR.write(0x780); // the line error flags
}

/// Sends one byte, or drops it if the port is stuck.
pub fn send(byte: u8) {
    if wait_while(FR_TX_FULL) {
        DR.write(u32::from(byte));
    }
}

/// Waits until everything has been sent.
pub fn flush() {
    wait_while(FR_BUSY);
}

/// Reads an address where this board has no memory or device.
#[cfg(feature = "test-bad-address")]
pub fn touch_nothing() {
    Register::at(0x9000_0000).read();
}

/// Reads a register of the DMA controller, which could copy any memory.
#[cfg(feature = "test-dma")]
pub fn touch_dma() {
    Register::at(PERIPHERALS + 0x7000).read();
}
