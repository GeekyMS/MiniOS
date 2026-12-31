//! Reads the firmware's hardware tables (ACPI) for the one thing MiniOS
//! needs from them: the IOMMU's table (DMAR), which says where each IOMMU
//! is and which devices it watches (D130, D131). The tables come from the
//! firmware, so they are checked like any untrusted input: every table
//! must lie inside the memory the loader listed, have the right signature,
//! length and checksum, and every structure inside must fit. Nothing here
//! panics or loops on bad input; limits keep the work small.

/// A PCI device: bus, device and function, as `bus << 8 | device << 3 |
/// function` (the form the IOMMU uses for "source IDs").
pub type Bdf = u16;

pub const fn bdf(bus: u8, device: u8, function: u8) -> Bdf {
    (bus as u16) << 8 | ((device & 0x1f) as u16) << 3 | (function & 7) as u16
}

/// The most IOMMU units, device scopes per unit and steps in a scope's
/// path MiniOS reads. A table with more is refused.
pub const MAX_UNITS: usize = 8;
pub const MAX_SCOPES: usize = 32;
pub const MAX_PATH: usize = 4;
/// The most tables listed in the XSDT that are looked at.
const MAX_TABLES: usize = 256;
const HEADER: usize = 36;

/// Memory holding the firmware's tables: pieces, each with its physical
/// address. Nothing outside them is ever read.
pub struct Memory<'a> {
    pub pieces: &'a [(u64, &'a [u8])],
}

impl<'a> Memory<'a> {
    /// `length` bytes at physical `address`, if they lie inside one piece.
    pub fn get(&self, address: u64, length: usize) -> Option<&'a [u8]> {
        self.pieces.iter().find_map(|&(start, bytes)| {
            let from = usize::try_from(address.checked_sub(start)?).ok()?;
            bytes.get(from..from.checked_add(length)?)
        })
    }
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn le64(b: &[u8], at: usize) -> u64 {
    u64::from(le32(b, at)) | u64::from(le32(b, at + 4)) << 32
}

fn sums_to_zero(bytes: &[u8]) -> bool {
    bytes.iter().fold(0_u8, |sum, &b| sum.wrapping_add(b)) == 0
}

/// A whole table at `address`: its header's signature must be `signature`,
/// its length must fit, and its checksum must hold.
fn table<'a>(
    memory: &Memory<'a>,
    address: u64,
    signature: &[u8; 4],
) -> Result<&'a [u8], &'static str> {
    let header = memory
        .get(address, HEADER)
        .ok_or("a firmware table is outside the memory listed for them")?;
    if &header[0..4] != signature {
        return Err("a firmware table has the wrong signature");
    }
    let length = le32(header, 4) as usize;
    if length < HEADER {
        return Err("a firmware table is shorter than its header");
    }
    let whole = memory
        .get(address, length)
        .ok_or("a firmware table runs outside the memory listed for them")?;
    if !sums_to_zero(whole) {
        return Err("a firmware table does not match its checksum");
    }
    Ok(whole)
}

/// The IOMMU's table (DMAR), found from the RSDP at `rsdp` through the
/// XSDT. `Ok(None)` if the firmware lists no IOMMU.
pub fn find_dmar<'a>(memory: &Memory<'a>, rsdp: u64) -> Result<Option<&'a [u8]>, &'static str> {
    if rsdp == 0 {
        return Err("the firmware gave no hardware tables");
    }
    let start = memory
        .get(rsdp, 36)
        .ok_or("the firmware's tables start outside the memory listed for them")?;
    if &start[0..8] != b"RSD PTR " || !sums_to_zero(&start[0..20]) {
        return Err("the firmware's tables start with a damaged pointer");
    }
    // ACPI 2.0 or later: the XSDT, with 64-bit addresses.
    if start[15] < 2 {
        return Err("the firmware's tables are older than ACPI 2.0");
    }
    let length = le32(start, 20) as usize;
    let whole = (36..=4096)
        .contains(&length)
        .then(|| memory.get(rsdp, length))
        .flatten()
        .ok_or("the firmware's tables start with a damaged pointer")?;
    if !sums_to_zero(whole) {
        return Err("the firmware's tables start with a damaged pointer");
    }
    let xsdt = table(memory, le64(start, 24), b"XSDT")?;
    let entries = &xsdt[HEADER..];
    if !entries.len().is_multiple_of(8) || entries.len() / 8 > MAX_TABLES {
        return Err("the firmware's list of tables is damaged");
    }
    let mut found = None;
    for at in (0..entries.len()).step_by(8) {
        let address = le64(entries, at);
        let Some(header) = memory.get(address, HEADER) else {
            // A table MiniOS cannot see is not the DMAR: that one must be
            // in the listed memory, or it is not found.
            continue;
        };
        if &header[0..4] == b"DMAR" {
            if found.is_some() {
                return Err("the firmware lists two IOMMU tables");
            }
            found = Some(table(memory, address, b"DMAR")?);
        }
    }
    Ok(found)
}

/// One device scope: a PCI device or bridge, or a non-PCI device such as
/// the I/O APIC, reached from `bus` through `path`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
    /// 1: a PCI device, 2: a PCI bridge and everything behind it, 3: an I/O
    /// APIC, 4: a timer (HPET), 5: an ACPI device.
    pub kind: u8,
    /// For an I/O APIC or timer: its number.
    pub id: u8,
    pub bus: u8,
    pub path: [(u8, u8); MAX_PATH],
    pub path_length: usize,
}

/// One IOMMU unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unit {
    /// Its registers: one page.
    pub base: u64,
    /// Whether it watches every PCI device no other unit lists.
    pub all: bool,
    pub segment: u16,
    pub scopes: [Scope; MAX_SCOPES],
    pub scope_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dmar {
    /// The widest address devices can use, in bits.
    pub address_width: u8,
    /// Bit 0: interrupt filtering is there. Bit 2: the firmware promises it
    /// kept its own DMA protection on while it ran.
    pub flags: u8,
    pub units: [Unit; MAX_UNITS],
    pub unit_count: usize,
}

const NO_SCOPE: Scope = Scope {
    kind: 0,
    id: 0,
    bus: 0,
    path: [(0, 0); MAX_PATH],
    path_length: 0,
};
const NO_UNIT: Unit = Unit {
    base: 0,
    all: false,
    segment: 0,
    scopes: [NO_SCOPE; MAX_SCOPES],
    scope_count: 0,
};

/// Reads a DMAR table already checked by `find_dmar`.
pub fn parse_dmar(table: &[u8]) -> Result<Dmar, &'static str> {
    const BAD: &str = "the IOMMU table is damaged";
    if table.len() < 48 || &table[0..4] != b"DMAR" {
        return Err(BAD);
    }
    let mut dmar = Dmar {
        address_width: table[36].saturating_add(1),
        flags: table[37],
        units: [NO_UNIT; MAX_UNITS],
        unit_count: 0,
    };
    let mut at = 48;
    while at < table.len() {
        let header = table.get(at..at + 4).ok_or(BAD)?;
        let (kind, length) = (le16(header, 0), usize::from(le16(header, 2)));
        // A zero length would never move on.
        let structure = (length >= 4)
            .then(|| table.get(at..at + length))
            .flatten()
            .ok_or(BAD)?;
        at += length;
        // Only units matter here; reserved memory for devices (RMRR) and
        // the rest are not used, since only the disk gets any memory.
        if kind != 0 {
            continue;
        }
        if structure.len() < 16 {
            return Err(BAD);
        }
        let unit = dmar
            .units
            .get_mut(dmar.unit_count)
            .ok_or("the IOMMU table lists too many units")?;
        unit.all = structure[4] & 1 != 0;
        unit.segment = le16(structure, 6);
        unit.base = le64(structure, 8);
        if unit.base == 0 || !unit.base.is_multiple_of(4096) {
            return Err("an IOMMU's registers are not where they can be");
        }
        let mut scopes = &structure[16..];
        while !scopes.is_empty() {
            let length = usize::from(*scopes.get(1).ok_or(BAD)?);
            if length < 8 || !length.is_multiple_of(2) || length > scopes.len() {
                return Err(BAD);
            }
            let (one, rest) = scopes.split_at(length);
            scopes = rest;
            let scope = unit
                .scopes
                .get_mut(unit.scope_count)
                .ok_or("an IOMMU lists too many devices")?;
            let steps = &one[6..];
            if steps.len() / 2 > MAX_PATH {
                return Err("a device is too deep behind bridges");
            }
            scope.kind = one[0];
            scope.id = one[4];
            scope.bus = one[5];
            scope.path_length = steps.len() / 2;
            for (slot, step) in scope.path.iter_mut().zip(steps.as_chunks::<2>().0) {
                *slot = (step[0], step[1]);
            }
            unit.scope_count += 1;
        }
        let base = unit.base;
        if dmar.units[..dmar.unit_count].iter().any(|u| u.base == base) {
            return Err("two IOMMUs share their registers");
        }
        dmar.unit_count += 1;
    }
    if dmar.unit_count == 0 {
        return Err("the IOMMU table lists no IOMMU");
    }
    Ok(dmar)
}

/// Reading a PCI bridge's bus numbers: `secondary(bridge)` gives the
/// first and last bus behind it.
pub type BusesBehind<'a> = &'a dyn Fn(Bdf) -> (u8, u8);

impl Scope {
    /// The device this scope names, following its path through bridges.
    fn device(&self, behind: BusesBehind) -> Option<Bdf> {
        let path = self.path.get(..self.path_length)?;
        let (&(device, function), bridges) = path.split_last()?;
        let mut bus = self.bus;
        for &(d, f) in bridges {
            bus = behind(bdf(bus, d, f)).0;
        }
        Some(bdf(bus, device, function))
    }

    /// Whether this scope covers PCI device `device`.
    fn covers(&self, device: Bdf, behind: BusesBehind) -> bool {
        let Some(named) = self.device(behind) else {
            return false;
        };
        match self.kind {
            1 => named == device,
            2 => {
                let (first, last) = behind(named);
                let bus = (device >> 8) as u8;
                named == device || (first..=last).contains(&bus) && first != 0
            }
            _ => false,
        }
    }
}

impl Dmar {
    pub fn units(&self) -> &[Unit] {
        &self.units[..self.unit_count.min(MAX_UNITS)]
    }

    /// The unit watching PCI device `device` on segment 0, if any: one
    /// that lists it, or else the one that watches everything not listed.
    pub fn unit_for(&self, device: Bdf, behind: BusesBehind) -> Option<&Unit> {
        let segment = |u: &&Unit| u.segment == 0;
        self.units()
            .iter()
            .filter(segment)
            .find(|u| {
                u.scopes[..u.scope_count]
                    .iter()
                    .any(|s| s.covers(device, behind))
            })
            .or_else(|| self.units().iter().filter(segment).find(|u| u.all))
    }

    /// The I/O APIC numbered `id`: the unit filtering its interrupts and
    /// its source ID, which the filter checks (D132).
    pub fn io_apic(&self, id: u8, behind: BusesBehind) -> Option<(&Unit, Bdf)> {
        self.units().iter().find_map(|u| {
            let scope = u.scopes[..u.scope_count]
                .iter()
                .find(|s| s.kind == 3 && s.id == id)?;
            Some((u, scope.device(behind)?))
        })
    }

    /// Whether the firmware promises it kept DMA protection on while it
    /// ran (D131's to-do).
    pub fn firmware_protected_startup(&self) -> bool {
        self.flags & 4 != 0
    }
}

#[cfg(test)]
mod tests;
