//! The PC's PS/2 keyboard controller (D112): every VM has one, and so do
//! many laptops for their own keyboard. Only the keyboard's port is used;
//! the mouse's stays off.
use super::port;
use crate::arch::lock::Lock;
use crate::keys::Keys;

const DATA: u16 = 0x60;
const STATUS: u16 = 0x64;
const COMMAND: u16 = 0x64;

const HAS_OUTPUT: u8 = 1;
const BUSY: u8 = 1 << 1;
/// The byte waiting is from the mouse's port.
const FROM_MOUSE: u8 = 1 << 5;

const READ_SETTINGS: u8 = 0x20;
const WRITE_SETTINGS: u8 = 0x60;
const MOUSE_OFF: u8 = 0xa7;
const KEYBOARD_OFF: u8 = 0xad;
const KEYBOARD_ON: u8 = 0xae;

/// Settings bits: interrupts from each port, each port's clock switched
/// off, and turning codes into the classic set that `keys` reads.
const KEYBOARD_INTERRUPT: u8 = 1;
const MOUSE_INTERRUPT: u8 = 1 << 1;
const KEYBOARD_CLOCK_OFF: u8 = 1 << 4;
const MOUSE_CLOCK_OFF: u8 = 1 << 5;
const CLASSIC_CODES: u8 = 1 << 6;

/// How often to check a busy controller before giving up, so that a stuck
/// one, or none at all, cannot hang the kernel.
const MAX_POLLS: u32 = 100_000;

static KEYS: Lock<Keys> = Lock::new(Keys::new());

fn wait(ready: impl Fn(u8) -> bool) -> Result<(), &'static str> {
    if (0..MAX_POLLS).any(|_| ready(port::read(STATUS))) {
        Ok(())
    } else {
        Err("the keyboard controller does not answer")
    }
}

fn command(byte: u8) -> Result<(), &'static str> {
    wait(|s| s & BUSY == 0)?;
    port::write(COMMAND, byte);
    Ok(())
}

/// Switches the keyboard's interrupt on, keeping what the firmware set up
/// otherwise. Fails if there is no controller.
pub fn init() -> Result<(), &'static str> {
    // WHY: with no controller at all, the port reads as all ones.
    if port::read(STATUS) == 0xff {
        return Err("this machine has no PS/2 keyboard controller");
    }
    command(KEYBOARD_OFF)?;
    command(MOUSE_OFF)?;
    // Whatever was typed before now is dropped.
    for _ in 0..16 {
        if port::read(STATUS) & HAS_OUTPUT == 0 {
            break;
        }
        port::read(DATA);
    }
    command(READ_SETTINGS)?;
    wait(|s| s & HAS_OUTPUT != 0)?;
    let settings = port::read(DATA);
    let settings = (settings | KEYBOARD_INTERRUPT | CLASSIC_CODES | MOUSE_CLOCK_OFF)
        & !(MOUSE_INTERRUPT | KEYBOARD_CLOCK_OFF);
    command(WRITE_SETTINGS)?;
    wait(|s| s & BUSY == 0)?;
    port::write(DATA, settings);
    command(KEYBOARD_ON)
}

/// Hands over what has been typed, at most `room` bytes. When there is no
/// room the controller keeps the next code, and sends no more interrupts
/// until it is read: input waits instead of being lost.
pub fn receive(room: usize, mut take: impl FnMut(u8)) {
    let mut given = 0;
    // Bounded, so that a stuck key cannot keep us in the handler.
    for _ in 0..32 {
        if given >= room {
            return;
        }
        let status = port::read(STATUS);
        if status & HAS_OUTPUT == 0 {
            return;
        }
        let code = port::read(DATA);
        if status & FROM_MOUSE != 0 {
            continue;
        }
        if let Some(byte) = KEYS.with(|keys| keys.take(code)) {
            take(byte);
            given += 1;
        }
    }
}
