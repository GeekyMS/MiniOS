//! Turns the PC's disk on, and only behind the IOMMU (D114, D131): every
//! device's memory copying is switched off first, every IOMMU unit is
//! switched on with only the disk let through, and only then may the disk
//! copy memory. Any doubt keeps the disk off.
use alloc::vec::Vec;
use core::fmt;

use super::interrupts::{self, Line};
use super::{HANDOVER, ahci, pci, vtd};
use crate::acpi::{self, Bdf, Memory};
use crate::arch::lock::{Lock, without_interrupts};
use crate::arch::memory;
use crate::handover::MAX_TABLE_RANGES;

pub enum Why {
    Text(&'static str),
    /// A device no IOMMU watches: it could copy any memory (D131).
    Unwatched(Bdf),
}

impl From<&'static str> for Why {
    fn from(why: &'static str) -> Self {
        Why::Text(why)
    }
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Why::Text(why) => f.write_str(why),
            Why::Unwatched(at) => write!(
                f,
                "device {:02x}:{:02x}.{} is outside every IOMMU's watch",
                at >> 8,
                (at >> 3) & 0x1f,
                at & 7
            ),
        }
    }
}

pub struct Started {
    pub sata: ahci::Sata,
    /// Whether the firmware promised it kept DMA protection on while it
    /// ran (D131's to-do).
    pub protected_startup: bool,
    pub units: usize,
}

/// The IOMMUs, once on. They stay on for good.
static IOMMUS: Lock<Vec<vtd::Iommu>> = Lock::new(Vec::new());

/// Pieces of the firmware's table memory, each with its physical address.
type Pieces = [(u64, &'static [u8]); MAX_TABLE_RANGES];

/// The firmware's table memory, mapped for reading, with the RSDP and how
/// many pieces there are. Once only.
fn firmware_tables() -> Result<(u64, Pieces, usize), Why> {
    let (rsdp, ranges, count) = HANDOVER.with(|h| {
        let h = h.as_ref().ok_or("the loader said nothing")?;
        let tables = h.firmware_tables()?;
        let mut ranges = [[0; 2]; MAX_TABLE_RANGES];
        ranges[..tables.len()].copy_from_slice(tables);
        Ok::<_, &'static str>((h.rsdp, ranges, tables.len()))
    })?;
    let mut pieces: Pieces = [(0, &[]); MAX_TABLE_RANGES];
    for (piece, &[start, end]) in pieces.iter_mut().zip(&ranges[..count]) {
        let bytes = memory::map_firmware_tables(start as usize, end as usize)
            .map_err(|_| "the firmware's tables cannot be mapped")?;
        *piece = (start, bytes);
    }
    Ok((rsdp, pieces, count))
}

pub fn start() -> Result<Started, Why> {
    let (rsdp, pieces, count) = firmware_tables()?;
    let tables = Memory {
        pieces: &pieces[..count],
    };
    let table = acpi::find_dmar(&tables, rsdp)?.ok_or("no IOMMU, so the disk stays off (D114)")?;
    let dmar = acpi::parse_dmar(table)?;

    // Every device's memory copying off first (D131). Bridges only pass on
    // what the devices behind them send, so they are left alone.
    let mut devices = Vec::new();
    pci::scan(&mut |d| devices.push(d));
    for d in devices.iter().filter(|d| !d.bridge) {
        pci::stop(d.at);
    }
    let disk = *devices
        .iter()
        .find(|d| d.class == pci::AHCI)
        .ok_or("no SATA controller")?;
    if let Some(d) = devices
        .iter()
        .find(|d| dmar.unit_for(d.at, &pci::buses_behind).is_none())
    {
        return Err(Why::Unwatched(d.at));
    }
    let disk_unit = dmar
        .unit_for(disk.at, &pci::buses_behind)
        .ok_or(Why::Unwatched(disk.at))?
        .base;
    let (apic_unit, source) = dmar
        .io_apic(interrupts::device_controller_id(), &pci::buses_behind)
        .ok_or("the IOMMU table does not name the interrupt controller")?;
    let apic_unit = apic_unit.base;

    let frame = || memory::allocate_frame().ok_or("no memory for the disk's mailbox");
    let (mailbox, buffer) = (frame()?, frame()?);
    let pages = vtd::DiskPages {
        at: disk.at,
        mailbox: mailbox.address(),
        buffer: buffer.address(),
    };
    let lines = [Line::Serial, Line::Keyboard].map(|line| vtd::Line {
        index: line.filter_entry(),
        vector: line.vector(),
        destination: interrupts::processor_id(),
        source,
    });
    for unit in dmar.units() {
        let iommu = vtd::start(
            unit,
            (unit.base == disk_unit).then_some(&pages),
            if unit.base == apic_unit { &lines } else { &[] },
        )?;
        if unit.base == apic_unit {
            without_interrupts(interrupts::use_filter);
        }
        IOMMUS.with(|list| list.push(iommu));
    }
    pci::let_copy(disk.at);
    let base = pci::registers(disk.at, 5).ok_or("the disk controller has no registers")?;
    let base = usize::try_from(base).map_err(|_| "the disk controller is out of reach")?;
    let sata = ahci::start(base, mailbox, buffer)?;
    Ok(Started {
        sata,
        protected_startup: dmar.firmware_protected_startup(),
        units: dmar.unit_count,
    })
}

/// Faults the IOMMUs recorded since last asked: blocked devices and
/// stopped interrupts.
#[cfg(feature = "test-programs")]
pub fn faults() -> Vec<crate::vtd_format::Fault> {
    IOMMUS.with(|list| list.iter().flat_map(vtd::Iommu::faults).collect())
}
