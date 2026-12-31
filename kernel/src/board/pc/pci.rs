//! PCI devices, found and set up through the classic configuration ports
//! (D130). Every device's memory copying is switched off here, and only
//! the disk's is switched back on, behind the IOMMU (D131).
use super::port;
use crate::acpi::{Bdf, bdf};

const ADDRESS: u16 = 0xcf8;
const DATA: u16 = 0xcfc;

const COMMAND: u8 = 0x04;
/// Answers memory reads and writes sent to it.
const MEMORY_SPACE: u32 = 1 << 1;
/// May copy memory (bus mastering).
const COPIES_MEMORY: u32 = 1 << 2;
/// Old-style interrupt pin switched off.
const NO_INTERRUPT_PIN: u32 = 1 << 10;

fn address(device: Bdf, offset: u8) -> u32 {
    0x8000_0000 | u32::from(device) << 8 | u32::from(offset & 0xfc)
}

pub fn read(device: Bdf, offset: u8) -> u32 {
    port::write32(ADDRESS, address(device, offset));
    port::read32(DATA)
}

fn write(device: Bdf, offset: u8, value: u32) {
    port::write32(ADDRESS, address(device, offset));
    port::write32(DATA, value);
}

#[derive(Clone, Copy)]
pub struct Device {
    pub at: Bdf,
    // Only the DMA attack test looks for a device by these.
    #[cfg_attr(not(feature = "test-programs"), allow(dead_code))]
    pub vendor: u16,
    #[cfg_attr(not(feature = "test-programs"), allow(dead_code))]
    pub id: u16,
    /// Class, subclass and interface, as one number: 0x010601 is a SATA
    /// controller that speaks AHCI.
    pub class: u32,
    /// A bridge to more buses.
    pub bridge: bool,
}

pub const AHCI: u32 = 0x01_0601;

/// Every PCI device on segment 0.
pub fn scan(each: &mut dyn FnMut(Device)) {
    for bus in 0..=255 {
        for slot in 0..32 {
            for function in 0..8 {
                let at = bdf(bus, slot, function);
                let first = read(at, 0);
                if first & 0xffff == 0xffff {
                    if function == 0 {
                        break;
                    }
                    continue;
                }
                let header = (read(at, 0x0c) >> 16) as u8;
                each(Device {
                    at,
                    vendor: first as u16,
                    id: (first >> 16) as u16,
                    class: read(at, 0x08) >> 8,
                    bridge: header & 0x7f == 1,
                });
                // Only multi-function devices have functions 1 to 7.
                if function == 0 && header & 0x80 == 0 {
                    break;
                }
            }
        }
    }
}

/// The first and last bus behind a bridge; (0, 0) for anything else.
pub fn buses_behind(device: Bdf) -> (u8, u8) {
    if (read(device, 0x0c) >> 16) & 0x7f != 1 {
        return (0, 0);
    }
    let buses = read(device, 0x18);
    ((buses >> 8) as u8, (buses >> 16) as u8)
}

/// Switches a device's memory copying and old-style interrupt pin off.
pub fn stop(device: Bdf) {
    let command = read(device, COMMAND) & 0xffff;
    write(
        device,
        COMMAND,
        (command & !COPIES_MEMORY) | NO_INTERRUPT_PIN,
    );
}

/// Lets a device answer at its registers and copy memory, with its
/// old-style interrupt pin still off. Only for the disk, once the IOMMU
/// confines it (D131).
pub fn let_copy(device: Bdf) {
    let command = read(device, COMMAND) & 0xffff;
    write(
        device,
        COMMAND,
        command | MEMORY_SPACE | COPIES_MEMORY | NO_INTERRUPT_PIN,
    );
}

/// Whether a device may copy memory now.
#[cfg(feature = "test-programs")]
pub fn copies_memory(device: Bdf) -> bool {
    read(device, COMMAND) & COPIES_MEMORY != 0
}

/// Where memory register area `n` (0 to 5) of a device is, if it is one:
/// its physical address.
pub fn registers(device: Bdf, n: u8) -> Option<u64> {
    let offset = 0x10 + 4 * n;
    let low = read(device, offset);
    if low & 1 != 0 {
        return None; // ports, not memory
    }
    let mut address = u64::from(low & !0xf);
    if (low >> 1) & 3 == 2 && n < 5 {
        address |= u64::from(read(device, offset + 4)) << 32;
    }
    (address != 0).then_some(address)
}

/// Test builds only: sets a device's own interrupt messages (MSI) to
/// write `data` to `address`, as a hostile device could. Says whether the
/// device has them.
#[cfg(feature = "test-programs")]
pub fn send_interrupts_to(device: Bdf, address: u32, data: u16) -> bool {
    // The list of extras starts at 0x34, if bit 4 of the status says so.
    if read(device, COMMAND) & (1 << 20) == 0 {
        return false;
    }
    let mut at = read(device, 0x34) as u8 & 0xfc;
    for _ in 0..48 {
        if at == 0 {
            return false;
        }
        let head = read(device, at);
        if head & 0xff == 0x05 {
            let control = (head >> 16) as u16;
            let wide = control & (1 << 7) != 0;
            write(device, at + 4, address);
            let data_at = if wide {
                write(device, at + 8, 0);
                at + 12
            } else {
                at + 8
            };
            write(device, data_at, u32::from(data));
            // On, one message.
            write(
                device,
                at,
                (head & 0xffff) | u32::from((control | 1) & !(7 << 4)) << 16,
            );
            return true;
        }
        at = (head >> 8) as u8 & 0xfc;
    }
    false
}
