//! The PC's I/O ports: a second way, besides memory addresses, to reach
//! devices. Only this board's code names one.
use core::arch::asm;

pub(super) fn read(port: u16) -> u8 {
    let value: u8;
    // SAFETY: ports named in `board::pc` are the serial port, the old
    // timer and interrupt chips. None of them can copy memory.
    // Necessary: only processor instructions reach ports.
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags))
    };
    value
}

pub(super) fn write(port: u16, value: u8) {
    // SAFETY: as in `read`.
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags))
    };
}
