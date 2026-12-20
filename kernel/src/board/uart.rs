//! The PL011 serial port on GPIO pins 14 and 15. Output only until B2.
use core::ptr::{read_volatile, write_volatile};

use super::chosen::PERIPHERALS;

const GPFSEL1: usize = PERIPHERALS + 0x20_0004;
const UART: usize = PERIPHERALS + 0x20_1000;
const DR: usize = UART;
const FR: usize = UART + 0x18;
const IBRD: usize = UART + 0x24;
const FBRD: usize = UART + 0x28;
const LCRH: usize = UART + 0x2c;
const CR: usize = UART + 0x30;
const IMSC: usize = UART + 0x38;
const ICR: usize = UART + 0x44;

const FR_BUSY: u32 = 1 << 3;
const FR_TX_FULL: u32 = 1 << 5;

/// How often to check a busy port before giving up, so that a stuck port
/// cannot hang the kernel.
const MAX_POLLS: u32 = 1_000_000;

fn read(reg: usize) -> u32 {
    // SAFETY: private, and only called with the aligned device register
    // addresses above, which are valid on the board checked at boot.
    unsafe { read_volatile(reg as *const u32) }
}

fn write(reg: usize, value: u32) {
    // SAFETY: as in `read`. None of these registers can start DMA or
    // otherwise touch memory.
    unsafe { write_volatile(reg as *mut u32, value) }
}

fn wait_while(flag: u32) -> bool {
    (0..MAX_POLLS).any(|_| read(FR) & flag == 0)
}

/// 115200 baud, 8 bits, no parity, assuming the firmware's default 48 MHz
/// UART clock.
pub fn init() {
    wait_while(FR_BUSY);
    write(CR, 0);
    // Pins 14 and 15 to function ALT0 (0b100), the PL011.
    let pins = read(GPFSEL1) & !(0o77 << 12);
    write(GPFSEL1, pins | (0o44 << 12));
    write(IMSC, 0);
    write(ICR, 0x7ff);
    write(IBRD, 26);
    write(FBRD, 3);
    write(LCRH, (0b11 << 5) | (1 << 4)); // 8 bits, FIFO on
    write(CR, (1 << 8) | 1); // transmit only
}

/// Sends one byte, or drops it if the port is stuck.
pub fn send(byte: u8) {
    if wait_while(FR_TX_FULL) {
        write(DR, u32::from(byte));
    }
}

/// Waits until everything has been sent.
pub fn flush() {
    wait_while(FR_BUSY);
}
