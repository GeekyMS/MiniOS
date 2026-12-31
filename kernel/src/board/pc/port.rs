//! The PC's I/O ports: a second way, besides memory addresses, to reach
//! devices. Only this board's code names one.
// WHY: `read`/`write` reach the serial port and old chips, which cannot copy
// memory. `read32`/`write32` also reach PCI configuration, which can turn a
// device's memory copying on: only `pci` uses them (D131).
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

pub(super) fn read32(port: u16) -> u32 {
    let value: u32;
    // SAFETY: only `pci` calls this, for PCI configuration (0xcf8, 0xcfc),
    // which reads and writes device settings, never memory.
    // Necessary: only processor instructions reach ports.
    unsafe {
        asm!("in eax, dx", in("dx") port, out("eax") value, options(nomem, nostack, preserves_flags))
    };
    value
}

pub(super) fn write32(port: u16, value: u32) {
    // SAFETY: as in `read32`. A write can turn a device's memory copying on;
    // `pci` does that only for the disk, behind the IOMMU (D131).
    unsafe {
        asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack, preserves_flags))
    };
}
