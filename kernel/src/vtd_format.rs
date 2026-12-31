//! The entries of an Intel IOMMU's tables (VT-d, D127), written bit by bit
//! as its specification lays them out. Kept apart from the driver so that
//! every layout is checked on the Mac.
use crate::acpi::Bdf;

/// The disk's addresses as it sees them (D131): its mailbox at 0x1000 and
/// its buffer at 0x2000. No other address leads anywhere, and none of these
/// is where the memory really is.
pub const MAILBOX: u64 = 0x1000;
pub const BUFFER: u64 = 0x2000;

/// A root table entry: present, pointing at the context table for one bus.
pub fn root_entry(context_table: u64) -> [u64; 2] {
    [context_table & !0xfff | 1, 0]
}

/// A context entry: present, for ordinary (untranslated) requests only,
/// translated through `levels` levels of tables at `tables`, in `domain`.
pub fn context_entry(tables: u64, levels: u32, domain: u16) -> [u64; 2] {
    let width = match levels {
        3 => 1,
        _ => 2,
    };
    [tables & !0xfff | 1, width | u64::from(domain) << 8]
}

/// A table entry: one level down, or a page at the last level. Readable,
/// and writable if `write`.
pub fn page_entry(address: u64, write: bool) -> u64 {
    address & !0xfff | 1 | u64::from(write) << 1
}

/// How many levels of tables to use, from the IOMMU's capability register:
/// three if it can, else four. `None` if it can do neither.
pub fn levels(capabilities: u64) -> Option<u32> {
    let widths = (capabilities >> 8) & 0x1f;
    if widths & 0b010 != 0 {
        Some(3)
    } else if widths & 0b100 != 0 {
        Some(4)
    } else {
        None
    }
}

/// Which entry of a level-`level` table (`levels` at the top, 1 at the
/// bottom) leads to `address`.
pub fn index(address: u64, level: u32) -> usize {
    ((address >> (12 + 9 * (level - 1))) & 0x1ff) as usize
}

/// An interrupt filter entry (D132): present, delivering `vector` to the
/// processor with ID `destination`, fixed and edge-triggered, and only for
/// interrupts that come from `source`, which the filter checks.
pub fn interrupt_entry(vector: u8, destination: u8, source: Bdf) -> [u64; 2] {
    [
        1 | u64::from(vector) << 16 | u64::from(destination) << 40,
        u64::from(source) | 1 << 18,
    ]
}

/// An I/O APIC line in the filter's format: its interrupts name filter
/// entry `index` instead of saying where they go.
pub fn io_apic_line(index: u16, vector: u8, masked: bool) -> u64 {
    let index = u64::from(index);
    u64::from(vector)
        | u64::from(masked) << 16
        | 1 << 48
        | (index & 0x7fff) << 49
        | (index >> 15) << 11
}

/// A fault the IOMMU recorded: who, at which address, and why. Read by
/// the tests only.
#[cfg_attr(
    all(target_os = "none", not(feature = "test-programs")),
    allow(dead_code)
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub source: Bdf,
    pub address: u64,
    pub reason: u8,
}

/// Reads a fault recording register, if it holds a fault.
#[cfg_attr(
    all(target_os = "none", not(feature = "test-programs")),
    allow(dead_code)
)]
pub fn fault(record: [u64; 2]) -> Option<Fault> {
    (record[1] >> 63 == 1).then(|| Fault {
        source: record[1] as u16,
        address: record[0] & !0xfff,
        reason: (record[1] >> 32) as u8,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acpi::bdf;

    #[test]
    fn entries_are_laid_out_as_the_specification_says() {
        assert_eq!(root_entry(0x12_3456), [0x12_3001, 0]);
        // Present, translation type 0, 3 levels (width 1), domain 1.
        assert_eq!(context_entry(0x4_5000, 3, 1), [0x4_5001, 0x101]);
        assert_eq!(context_entry(0x4_5000, 4, 7), [0x4_5001, 0x702]);
        assert_eq!(page_entry(0x9_8765, false), 0x9_8001);
        assert_eq!(page_entry(0x9_8000, true), 0x9_8003);
        // Bits 8 to 12 say which widths it supports.
        assert_eq!(levels(0b00110 << 8), Some(3));
        assert_eq!(levels(0b00100 << 8), Some(4));
        assert_eq!(levels(0b01000 << 8), None);
        assert_eq!(levels(0), None);
        // The mailbox and buffer are entries 1 and 2 of the last table,
        // reached through entry 0 above it.
        for level in 2..=4 {
            assert_eq!(index(MAILBOX, level), 0);
            assert_eq!(index(BUFFER, level), 0);
        }
        assert_eq!((index(MAILBOX, 1), index(BUFFER, 1)), (1, 2));
        assert_eq!(index(0x40_0000_0000, 4), 0);
        assert_eq!(index(0x80_0000_0000, 4), 1);
        assert_eq!(index(0x20_0000, 2), 1);
    }

    #[test]
    fn interrupt_entries_check_their_source() {
        let e = interrupt_entry(34, 2, bdf(0xf0, 0x1f, 0));
        // Present, fixed, edge, physical; vector at 16, destination at 40.
        assert_eq!(e[0], 1 | 34 << 16 | 2 << 40);
        // Source ID in the low 16 bits; "check all 16 bits of it" at 18.
        assert_eq!(e[1], 0xf0f8 | 1 << 18);
        // An I/O APIC line naming entry 1, vector 34.
        assert_eq!(io_apic_line(1, 34, false), 34 | 1 << 48 | 1 << 49);
        assert_eq!(io_apic_line(1, 34, true), 34 | 1 << 16 | 1 << 48 | 1 << 49);
        assert_eq!(io_apic_line(0x8001, 0, false), 1 << 48 | 1 << 49 | 1 << 11);
    }

    #[test]
    fn faults_are_read_only_when_recorded() {
        assert_eq!(fault([0x1234_5678, 0]), None);
        assert_eq!(
            fault([0xfee0_0abc, 1 << 63 | 0x22 << 32 | 0x0018]),
            Some(Fault {
                source: 0x0018,
                address: 0xfee0_0000,
                reason: 0x22
            })
        );
    }
}
