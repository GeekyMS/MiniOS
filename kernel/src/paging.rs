//! Builds the page tables: the rules the processor checks on every memory
//! access. This only computes numbers; `arch::memory` switches them on.
//!
//! The rules are the same on both processors; only how an entry is written
//! differs (`Arm`, `X86`). Both are tested on the Mac.
use core::marker::PhantomData;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// Physical address `p` is at `KERNEL_BASE + p` for the kernel (D56). On
/// the PC this is the last of the 512 top-level entries.
pub const KERNEL_BASE: usize = 0xffff_ff80_0000_0000;

pub const PAGE: usize = 4096;
pub const BLOCK: usize = 2 << 20;
const ENTRIES: usize = 512;
/// Programs live below this address, the kernel far above it.
pub const PROGRAM_END: usize = 1 << 39;

/// What the kernel may do with some memory. Programs get nothing, and
/// nothing is both writable and runnable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Code,
    ReadOnly,
    Data,
    Device,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapError {
    /// Not aligned to pages, or outside the range the tables cover.
    BadAddress,
    AlreadyMapped,
    OutOfTables,
}

/// How one processor writes the entries of the kernel's tables.
pub trait Format {
    /// The bits of an entry that hold an address.
    const ADDRESS: u64;
    /// A link to the table at `physical`.
    fn link(physical: u64) -> u64;
    /// Whether an entry above the last level links to another table.
    fn is_link(entry: u64) -> bool;
    /// Memory the kernel may use: 2 MB if `block`, else one page.
    fn memory(physical: u64, access: Access, block: bool) -> u64;
    fn is_valid(entry: u64) -> bool;
    fn writable_and_runnable(entry: u64) -> bool;
    fn open_to_programs(entry: u64) -> bool;

    /// A program table entry mapping one page.
    fn program_page(physical: u64, access: ProgramAccess) -> u64;
    /// A program table entry linking to the next table down.
    fn program_link(physical: u64) -> u64;
    /// The exact rules of a program page with this access, address aside.
    fn program_rules(access: ProgramAccess) -> u64;
    /// What is wrong with a program page entry that has none of those
    /// exact rules.
    fn program_page_fault(entry: u64) -> &'static str;
}

#[cfg(any(test, target_arch = "aarch64"))]
/// The ARMv8-A format (Pi).
pub struct Arm;

#[cfg(any(test, target_arch = "aarch64"))]
const VALID: u64 = 1;
#[cfg(any(test, target_arch = "aarch64"))]
/// A link to another table, or at the last level a page.
const TABLE_OR_PAGE: u64 = 0b11;
#[cfg(any(test, target_arch = "aarch64"))]
const FOR_PROGRAMS: u64 = 1 << 6;
#[cfg(any(test, target_arch = "aarch64"))]
const READ_ONLY: u64 = 1 << 7;
#[cfg(any(test, target_arch = "aarch64"))]
const SHARED: u64 = 0b11 << 8;
#[cfg(any(test, target_arch = "aarch64"))]
const ACCESSED: u64 = 1 << 10;
#[cfg(any(test, target_arch = "aarch64"))]
/// Belongs to one program's address-space number, not to everyone.
const NOT_GLOBAL: u64 = 1 << 11;
#[cfg(any(test, target_arch = "aarch64"))]
const NO_KERNEL_RUN: u64 = 1 << 53;
#[cfg(any(test, target_arch = "aarch64"))]
const NO_PROGRAM_RUN: u64 = 1 << 54;
#[cfg(any(test, target_arch = "aarch64"))]
/// On a link: nothing below it may run as kernel code.
const NO_KERNEL_RUN_BELOW: u64 = 1 << 59;
#[cfg(any(test, target_arch = "aarch64"))]
const ADDRESS: u64 = 0x0000_ffff_ffff_f000;
#[cfg(any(test, target_arch = "aarch64"))]
/// Which memory type in MAIR_EL1 (set in `boot.s`): 0 normal, 1 device.
const DEVICE: u64 = 1 << 2;

#[cfg(any(test, target_arch = "aarch64"))]
impl Format for Arm {
    const ADDRESS: u64 = ADDRESS;

    fn link(physical: u64) -> u64 {
        (physical & ADDRESS) | TABLE_OR_PAGE
    }

    fn is_link(entry: u64) -> bool {
        entry & TABLE_OR_PAGE == TABLE_OR_PAGE
    }

    fn memory(physical: u64, access: Access, block: bool) -> u64 {
        let kind = if block { VALID } else { TABLE_OR_PAGE };
        (physical & ADDRESS) | access_bits(access) | kind
    }

    fn is_valid(entry: u64) -> bool {
        entry & VALID != 0
    }

    fn writable_and_runnable(entry: u64) -> bool {
        entry & READ_ONLY == 0 && entry & NO_KERNEL_RUN == 0
    }

    fn open_to_programs(entry: u64) -> bool {
        entry & FOR_PROGRAMS != 0 || entry & NO_PROGRAM_RUN == 0
    }

    fn program_page(physical: u64, access: ProgramAccess) -> u64 {
        (physical & ADDRESS) | Self::program_rules(access)
    }

    fn program_link(physical: u64) -> u64 {
        (physical & ADDRESS) | TABLE_OR_PAGE | NO_KERNEL_RUN_BELOW
    }

    fn program_rules(access: ProgramAccess) -> u64 {
        let common =
            VALID | TABLE_OR_PAGE | ACCESSED | SHARED | NOT_GLOBAL | FOR_PROGRAMS | NO_KERNEL_RUN;
        common
            | match access {
                ProgramAccess::Code => READ_ONLY,
                ProgramAccess::Data => NO_PROGRAM_RUN,
                ProgramAccess::ReadOnly => READ_ONLY | NO_PROGRAM_RUN,
            }
    }

    fn program_page_fault(entry: u64) -> &'static str {
        if entry & READ_ONLY == 0 && entry & NO_PROGRAM_RUN == 0 {
            return "program memory that is both writable and runnable";
        }
        if entry & NO_KERNEL_RUN == 0 {
            return "program memory the kernel could run";
        }
        if entry & NOT_GLOBAL == 0 {
            return "program memory visible in every address space";
        }
        "program memory with unexpected rules"
    }
}

#[cfg(any(test, target_arch = "aarch64"))]
fn access_bits(access: Access) -> u64 {
    let common = VALID | ACCESSED | SHARED | NO_PROGRAM_RUN;
    common
        | match access {
            Access::Code => READ_ONLY,
            Access::ReadOnly => READ_ONLY | NO_KERNEL_RUN,
            Access::Data => NO_KERNEL_RUN,
            Access::Device => NO_KERNEL_RUN | DEVICE,
        }
}

#[cfg(any(test, target_arch = "x86_64"))]
/// The x86-64 format (PC).
pub struct X86;

#[cfg(any(test, target_arch = "x86_64"))]
mod x86 {
    pub const PRESENT: u64 = 1;
    pub const WRITABLE: u64 = 1 << 1;
    pub const FOR_PROGRAMS: u64 = 1 << 2;
    /// With `NO_CACHE`: device memory, never cached.
    pub const WRITE_THROUGH: u64 = 1 << 3;
    pub const NO_CACHE: u64 = 1 << 4;
    /// Set by the processor when it uses an entry.
    pub const ACCESSED: u64 = 1 << 5;
    /// Set by the processor when it writes to a page.
    pub const DIRTY: u64 = 1 << 6;
    /// Above the last level: 2 MB of memory instead of a link.
    pub const BIG: u64 = 1 << 7;
    /// Kept when the processor switches to a program's tables. Never used
    /// (D121): the kernel must vanish when a program runs.
    pub const GLOBAL: u64 = 1 << 8;
    pub const NO_RUN: u64 = 1 << 63;
    pub const ADDRESS: u64 = 0x000f_ffff_ffff_f000;
}

#[cfg(any(test, target_arch = "x86_64"))]
impl Format for X86 {
    const ADDRESS: u64 = x86::ADDRESS;

    fn link(physical: u64) -> u64 {
        (physical & x86::ADDRESS) | x86::PRESENT | x86::WRITABLE
    }

    fn is_link(entry: u64) -> bool {
        entry & x86::PRESENT != 0 && entry & x86::BIG == 0
    }

    fn memory(physical: u64, access: Access, block: bool) -> u64 {
        use x86::*;
        let size = if block { BIG } else { 0 };
        (physical & ADDRESS)
            | PRESENT
            | size
            | match access {
                Access::Code => 0,
                Access::ReadOnly => NO_RUN,
                Access::Data => WRITABLE | NO_RUN,
                Access::Device => WRITABLE | NO_RUN | WRITE_THROUGH | NO_CACHE,
            }
    }

    fn is_valid(entry: u64) -> bool {
        entry & x86::PRESENT != 0
    }

    fn writable_and_runnable(entry: u64) -> bool {
        entry & x86::WRITABLE != 0 && entry & x86::NO_RUN == 0
    }

    fn open_to_programs(entry: u64) -> bool {
        entry & x86::FOR_PROGRAMS != 0
    }

    fn program_page(physical: u64, access: ProgramAccess) -> u64 {
        (physical & x86::ADDRESS) | Self::program_rules(access)
    }

    // WHY: the bits the processor would set as it walks (used, written) are
    // set from the start, so the tables never change under the audit.
    fn program_link(physical: u64) -> u64 {
        use x86::*;
        (physical & ADDRESS) | PRESENT | WRITABLE | FOR_PROGRAMS | ACCESSED
    }

    fn program_rules(access: ProgramAccess) -> u64 {
        use x86::*;
        // The kernel can never run any of it: SMEP (D115).
        let common = PRESENT | FOR_PROGRAMS | ACCESSED;
        common
            | match access {
                ProgramAccess::Code => 0,
                ProgramAccess::Data => WRITABLE | DIRTY | NO_RUN,
                ProgramAccess::ReadOnly => NO_RUN,
            }
    }

    fn program_page_fault(entry: u64) -> &'static str {
        use x86::*;
        if entry & WRITABLE != 0 && entry & NO_RUN == 0 {
            return "program memory that is both writable and runnable";
        }
        if entry & GLOBAL != 0 {
            return "program memory visible in every address space";
        }
        "program memory with unexpected rules"
    }
}

/// The PC's top-table entry that gives the kernel its half: a link to the
/// table at `physical`.
#[cfg(target_arch = "x86_64")]
pub fn kernel_half(physical: usize) -> u64 {
    X86::link(physical as u64)
}

/// The door's entry in every program's top table (D121): kernel-only, and
/// marked used from the start, so the processor never changes it and the
/// audit can expect it exactly (D125).
#[cfg(target_arch = "x86_64")]
pub fn door_link(physical: usize) -> u64 {
    X86::link(physical as u64) | x86::ACCESSED
}

/// The format of the processor the kernel is built for.
#[cfg_attr(test, allow(dead_code))]
#[cfg(target_arch = "x86_64")]
pub type KernelTables<const N: usize> = Tables<X86, N>;
#[cfg_attr(test, allow(dead_code))]
#[cfg(not(target_arch = "x86_64"))]
pub type KernelTables<const N: usize> = Tables<Arm, N>;

#[repr(C, align(4096))]
struct Table([AtomicU64; ENTRIES]);

/// A fixed set of `N` tables. Table 0 is the one for 1 GB steps: the top
/// on the Pi, the one below the top on the PC.
#[repr(C)]
pub struct Tables<F, const N: usize> {
    tables: [Table; N],
    used: AtomicUsize,
    format: PhantomData<F>,
}

impl<F: Format, const N: usize> Tables<F, N> {
    pub const fn new() -> Self {
        Self {
            tables: [const { Table([const { AtomicU64::new(0) }; ENTRIES]) }; N],
            used: AtomicUsize::new(1),
            format: PhantomData,
        }
    }

    /// Where these tables are in physical memory, as the processor needs it.
    pub fn physical(&self) -> usize {
        (&raw const self.tables).addr().wrapping_sub(KERNEL_BASE)
    }

    fn entry(&self, table: usize, index: usize) -> Option<&AtomicU64> {
        self.tables.get(table)?.0.get(index)
    }

    /// The table an entry links to.
    fn follow(&self, entry: u64) -> Option<usize> {
        let offset =
            ((entry & F::ADDRESS) as usize).checked_sub(self.physical() & F::ADDRESS as usize)?;
        (F::is_link(entry) && offset / PAGE < N).then_some(offset / PAGE)
    }

    /// The next table down, created if it is not there yet.
    fn descend(&self, table: usize, index: usize) -> Result<usize, MapError> {
        let entry = self.entry(table, index).ok_or(MapError::BadAddress)?;
        let value = entry.load(Ordering::Relaxed);
        if value != 0 {
            return self.follow(value).ok_or(MapError::AlreadyMapped);
        }
        let new = self.used.load(Ordering::Relaxed);
        if new >= N {
            return Err(MapError::OutOfTables);
        }
        self.used.store(new + 1, Ordering::Relaxed);
        entry.store(
            F::link((self.physical() + new * PAGE) as u64),
            Ordering::Relaxed,
        );
        Ok(new)
    }

    /// Gives the kernel `access` to physical memory `start..end`.
    pub fn map(&self, start: usize, end: usize, access: Access) -> Result<(), MapError> {
        self.map_at(start, start, end, access)
    }

    /// Like `map`, but at `KERNEL_BASE + place` instead of the usual spot.
    pub fn map_at(
        &self,
        place: usize,
        start: usize,
        end: usize,
        access: Access,
    ) -> Result<(), MapError> {
        let size = end.checked_sub(start).ok_or(MapError::BadAddress)?;
        let place_end = place.checked_add(size).ok_or(MapError::BadAddress)?;
        if !place.is_multiple_of(PAGE) || place_end > ENTRIES << 30 {
            return Err(MapError::BadAddress);
        }
        if !start.is_multiple_of(PAGE) || !end.is_multiple_of(PAGE) || end > ENTRIES << 30 {
            return Err(MapError::BadAddress);
        }
        let mut done = 0;
        while done < size {
            let (at, from) = (place + done, start + done);
            let level_2 = self.descend(0, at >> 30)?;
            let index = (at >> 21) % ENTRIES;
            let whole_block =
                at.is_multiple_of(BLOCK) && from.is_multiple_of(BLOCK) && size - done >= BLOCK;
            let (entry, step) = if whole_block {
                (self.entry(level_2, index), BLOCK)
            } else {
                let level_3 = self.descend(level_2, index)?;
                (self.entry(level_3, (at >> 12) % ENTRIES), PAGE)
            };
            let entry = entry.ok_or(MapError::BadAddress)?;
            if entry.load(Ordering::Relaxed) != 0 {
                return Err(MapError::AlreadyMapped);
            }
            entry.store(
                F::memory(from as u64, access, step == BLOCK),
                Ordering::Relaxed,
            );
            done += step;
        }
        Ok(())
    }

    /// Points one page at `physical` as kernel data, or at nothing. Only for
    /// the page the kernel uses to look into program memory (D68): every
    /// other rule can only ever be added.
    pub fn set_window(&self, place: usize, physical: Option<usize>) -> Result<(), MapError> {
        if !place.is_multiple_of(PAGE) || place >= ENTRIES << 30 {
            return Err(MapError::BadAddress);
        }
        let level_2 = self.descend(0, place >> 30)?;
        let level_3 = self.descend(level_2, (place >> 21) % ENTRIES)?;
        let entry = self
            .entry(level_3, (place >> 12) % ENTRIES)
            .ok_or(MapError::BadAddress)?;
        let value = match physical {
            Some(p) if p.is_multiple_of(PAGE) && p < ENTRIES << 30 => {
                F::memory(p as u64, Access::Data, false)
            }
            Some(_) => return Err(MapError::BadAddress),
            None => 0,
        };
        entry.store(value, Ordering::Relaxed);
        Ok(())
    }

    /// Shows `each` every piece of memory mapped: where it appears (from
    /// `KERNEL_BASE`), how long it is, and where it is in physical memory.
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    pub fn each_mapping(&self, each: &mut dyn FnMut(usize, usize, usize)) {
        self.each_mapping_in(0, 1, 0, each);
    }

    fn each_mapping_in(
        &self,
        table: usize,
        level: u32,
        base: usize,
        each: &mut dyn FnMut(usize, usize, usize),
    ) {
        let Some(entries) = self.tables.get(table) else {
            return;
        };
        let step = 1 << (12 + 9 * (3 - level));
        for (i, entry) in entries.0.iter().enumerate() {
            let entry = entry.load(Ordering::Relaxed);
            if !F::is_valid(entry) {
                continue;
            }
            let place = base + i * step;
            if level < 3 && F::is_link(entry) {
                if let Some(below) = self.follow(entry) {
                    self.each_mapping_in(below, level + 1, place, each);
                }
                continue;
            }
            each(place, step, (entry & F::ADDRESS) as usize);
        }
    }

    /// Goes through the finished tables the way the processor would and
    /// checks that no memory is both writable and runnable, and that
    /// programs can reach none of it.
    pub fn audit(&self) -> Result<(), &'static str> {
        self.audit_table(0, 1)
    }

    fn audit_table(&self, table: usize, level: u32) -> Result<(), &'static str> {
        let Some(entries) = self.tables.get(table) else {
            return Err("a link to a table that does not exist");
        };
        for entry in &entries.0 {
            let entry = entry.load(Ordering::Relaxed);
            if !F::is_valid(entry) {
                continue;
            }
            if level < 3 && F::is_link(entry) {
                let below = self
                    .follow(entry)
                    .ok_or("a link to a table that is not the kernel's")?;
                self.audit_table(below, level + 1)?;
                continue;
            }
            if F::writable_and_runnable(entry) {
                return Err("memory that is both writable and runnable");
            }
            if F::open_to_programs(entry) {
                return Err("kernel memory open to programs");
            }
        }
        Ok(())
    }
}

/// What a program may do with one of its pages. Nothing is both writable
/// and runnable, and the kernel may never run any of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramAccess {
    Code,
    Data,
    /// Constants: neither writable nor runnable.
    ReadOnly,
}

/// The format of the processor the kernel is built for: the Pi's on the
/// Mac, where the tests run.
#[cfg(target_arch = "x86_64")]
type Kernel = X86;
#[cfg(not(target_arch = "x86_64"))]
type Kernel = Arm;

#[cfg(any(test, programs))]
/// Which entry of a program table at `level` (1 to 3) covers an address.
pub fn index(address: usize, level: u32) -> usize {
    (address >> (12 + 9 * (3 - level.min(3)))) % ENTRIES
}

#[cfg(any(test, programs))]
/// A program table entry mapping one page.
pub fn program_page(physical: usize, access: ProgramAccess) -> u64 {
    Kernel::program_page(physical as u64, access)
}

#[cfg(any(test, programs))]
/// A program table entry linking to the next table down.
pub fn program_link(physical: usize) -> u64 {
    Kernel::program_link(physical as u64)
}

#[cfg(any(test, programs))]
/// Where a program table entry links to, if it is a link.
pub fn link_target(entry: u64) -> Option<usize> {
    link_target_in::<Kernel>(entry)
}

#[cfg(any(test, programs))]
fn link_target_in<F: Format>(entry: u64) -> Option<usize> {
    let physical = entry & F::ADDRESS;
    (entry == F::program_link(physical)).then_some(physical as usize)
}

#[cfg(any(test, programs))]
fn check_program_page_in<F: Format>(entry: u64) -> Result<usize, &'static str> {
    let physical = entry & F::ADDRESS;
    let rules = entry & !F::ADDRESS;
    let all = [
        ProgramAccess::Code,
        ProgramAccess::Data,
        ProgramAccess::ReadOnly,
    ];
    if all.iter().any(|&a| F::program_rules(a) == rules) {
        return Ok(physical as usize);
    }
    Err(F::program_page_fault(entry))
}

/// A program's page tables, as the audit sees them (D125).
#[cfg(any(test, programs))]
pub trait ProgramTables {
    /// How many tables it owns. Table 0 is the top one.
    fn count(&self) -> usize;
    /// Where table `table` is.
    fn address(&self, table: usize) -> usize;
    /// Entry `at` of table `table`.
    fn entry(&mut self, table: usize, at: usize) -> u64;
    /// The frame and rules of the page the program holds at `address`.
    fn expected(&self, address: usize) -> Option<(usize, ProgramAccess)>;
    /// How many pages it holds.
    fn pages(&self) -> usize;
}

/// The most tables a program's audit can follow: far more than the most a
/// program can have (`layout`).
#[cfg(any(test, programs))]
const MAX_PROGRAM_TABLES: usize = 1024;

#[cfg(any(test, programs))]
#[cfg_attr(test, allow(dead_code))]
/// Checks every entry of a program's tables against what it holds (D125):
/// links only above the last level, each to a table it owns and reached
/// only once; pages only at the last level, each exactly the frame and
/// rules recorded for its address; every page it holds mapped, and every
/// table it owns in use. On a PC the top table holds only the link down
/// and `door`.
pub fn audit_program_tables(
    tables: &mut dyn ProgramTables,
    door: Option<u64>,
) -> Result<(), &'static str> {
    audit_program_tables_in::<Kernel>(tables, door)
}

#[cfg(any(test, programs))]
fn audit_program_tables_in<F: Format>(
    t: &mut dyn ProgramTables,
    door: Option<u64>,
) -> Result<(), &'static str> {
    let count = t.count();
    if count == 0 || count > MAX_PROGRAM_TABLES {
        return Err("more tables than the audit can follow");
    }
    let mut seen = [0u64; MAX_PROGRAM_TABLES / 64];
    seen[0] = 1;
    let mut pages = 0;
    match door {
        Some(door) => {
            for at in 0..ENTRIES {
                let entry = t.entry(0, at);
                match at {
                    0 => {
                        let first = follow::<F>(t, &mut seen, entry)?;
                        walk::<F>(t, &mut seen, first, 1, 0, &mut pages)?;
                    }
                    511 if entry == door => {}
                    511 => return Err("the door into the kernel is not where it belongs"),
                    _ if entry == 0 => {}
                    _ => return Err("the top table holds more than the program and the door"),
                }
            }
        }
        None => walk::<F>(t, &mut seen, 0, 1, 0, &mut pages)?,
    }
    if pages != t.pages() {
        return Err("a page the program holds is not in its tables");
    }
    if (0..count).any(|i| seen[i / 64] & (1 << (i % 64)) == 0) {
        return Err("a table the program owns is not in use");
    }
    Ok(())
}

/// The table a link entry leads to, marked as reached.
#[cfg(any(test, programs))]
fn follow<F: Format>(
    t: &mut dyn ProgramTables,
    seen: &mut [u64],
    entry: u64,
) -> Result<usize, &'static str> {
    let target =
        link_target_in::<F>(entry).ok_or("a page or a broken entry where only links belong")?;
    let table = (0..t.count())
        .find(|&i| t.address(i) == target)
        .ok_or("a link to a table the program does not own")?;
    let bit = 1 << (table % 64);
    if seen[table / 64] & bit != 0 {
        return Err("a table linked twice, or a link back up");
    }
    seen[table / 64] |= bit;
    Ok(table)
}

/// Checks the table at `level`, which covers the addresses from `base`.
#[cfg(any(test, programs))]
fn walk<F: Format>(
    t: &mut dyn ProgramTables,
    seen: &mut [u64],
    table: usize,
    level: u32,
    base: usize,
    pages: &mut usize,
) -> Result<(), &'static str> {
    for at in 0..ENTRIES {
        let entry = t.entry(table, at);
        if entry == 0 {
            continue;
        }
        let address = base | at << (12 + 9 * (3 - level));
        if level < 3 {
            let next = follow::<F>(t, seen, entry)?;
            walk::<F>(t, seen, next, level + 1, address, pages)?;
            continue;
        }
        if link_target_in::<F>(entry).is_some() {
            return Err("a link where only pages belong");
        }
        let frame = check_program_page_in::<F>(entry)?;
        let (expected, access) = t
            .expected(address)
            .ok_or("a page at an address the program does not hold")?;
        if frame != expected {
            return Err("a page showing a frame that is not the program's own there");
        }
        if entry != F::program_page(frame as u64, access) {
            return Err("a page with rules other than its part's");
        }
        *pages += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: usize = 1 << 30;

    impl<F: Format, const N: usize> Tables<F, N> {
        /// Looks an address up the way the processor does.
        fn look_up(&self, at: usize) -> Option<(usize, u64)> {
            let mut table = 0;
            for shift in [30, 21, 12] {
                let entry = self
                    .entry(table, (at >> shift) % ENTRIES)?
                    .load(Ordering::Relaxed);
                if !F::is_valid(entry) {
                    return None;
                }
                if shift == 12 || !F::is_link(entry) {
                    let base = (entry & F::ADDRESS) as usize;
                    return Some((base + at % (1 << shift), entry));
                }
                table = self.follow(entry)?;
            }
            None
        }
    }

    #[test]
    fn every_mapping_is_shown() {
        every_mapping_is_shown_in::<Arm>();
        every_mapping_is_shown_in::<X86>();
    }

    fn every_mapping_is_shown_in<F: Format>() {
        let t = Box::new(Tables::<F, 6>::new());
        t.map(BLOCK, 2 * BLOCK, Access::Data).unwrap();
        t.map_at(GB, 3 * PAGE, 5 * PAGE, Access::Code).unwrap();
        let mut seen = Vec::new();
        t.each_mapping(&mut |place, length, start| seen.push((place, length, start)));
        assert_eq!(
            seen,
            [
                (BLOCK, BLOCK, BLOCK),
                (GB, PAGE, 3 * PAGE),
                (GB + PAGE, PAGE, 4 * PAGE)
            ]
        );
    }

    #[test]
    fn mapped_memory_translates_and_everything_else_does_not() {
        mapped_memory_translates_and_everything_else_does_not_in::<Arm>();
        mapped_memory_translates_and_everything_else_does_not_in::<X86>();
    }

    fn mapped_memory_translates_and_everything_else_does_not_in<F: Format>() {
        let t = Box::new(Tables::<F, 6>::new());
        t.map(0x8_0000, 0x9_0000, Access::Code).unwrap();
        t.map(BLOCK - PAGE, 3 * BLOCK + PAGE, Access::Data).unwrap();
        t.map(GB, GB + PAGE, Access::Device).unwrap();
        t.audit().unwrap();
        for at in [0x8_0123, 0x8_ffff, BLOCK - 1, BLOCK, 2 * BLOCK + 5, GB + 64] {
            assert_eq!(t.look_up(at).unwrap().0, at, "{at:#x}");
        }
        for at in [
            0,
            0x7_ffff,
            0x9_0000,
            3 * BLOCK + PAGE,
            GB - 1,
            GB + PAGE,
            2 * GB,
        ] {
            assert_eq!(t.look_up(at), None, "{at:#x}");
        }
    }

    #[test]
    fn memory_can_appear_somewhere_else_too() {
        memory_can_appear_somewhere_else_too_in::<Arm>();
        memory_can_appear_somewhere_else_too_in::<X86>();
    }

    fn memory_can_appear_somewhere_else_too_in<F: Format>() {
        let t = Box::new(Tables::<F, 6>::new());
        t.map(0, 2 * BLOCK, Access::Data).unwrap();
        // Lines up with a block here but not there, so it must use pages.
        t.map_at(GB, BLOCK + PAGE, 2 * BLOCK, Access::Data).unwrap();
        assert_eq!(t.look_up(GB + 5).unwrap().0, BLOCK + PAGE + 5);
        assert_eq!(t.look_up(GB + BLOCK - PAGE), None);
        assert_eq!(
            t.map_at(usize::MAX - PAGE + 1, 0, PAGE, Access::Data),
            Err(MapError::BadAddress)
        );
        assert_eq!(
            t.map_at(2 * GB, PAGE, 0, Access::Data),
            Err(MapError::BadAddress)
        );
    }

    #[test]
    fn each_kind_of_access_has_exactly_its_rights() {
        let t = Box::new(Tables::<Arm, 3>::new());
        use Access::*;
        for (i, (access, writable, runnable, device)) in [
            (Code, false, true, false),
            (ReadOnly, false, false, false),
            (Data, true, false, false),
            (Device, true, false, true),
        ]
        .into_iter()
        .enumerate()
        {
            t.map(i * PAGE, (i + 1) * PAGE, access).unwrap();
            let (_, e) = t.look_up(i * PAGE).unwrap();
            assert_eq!(e & (1 << 7) == 0, writable, "{access:?}");
            assert_eq!(e & (1 << 53) == 0, runnable, "{access:?}");
            assert_eq!(e & (0b111 << 2) != 0, device, "{access:?}");
            assert_eq!(e & (1 << 6), 0, "open to programs: {access:?}");
            assert_ne!(e & (1 << 54), 0, "runnable by programs: {access:?}");
        }
    }

    #[test]
    fn bad_requests_are_errors() {
        bad_requests_are_errors_in::<Arm>();
        bad_requests_are_errors_in::<X86>();
    }

    fn bad_requests_are_errors_in<F: Format>() {
        let t = Box::new(Tables::<F, 3>::new());
        assert_eq!(t.map(1, PAGE, Access::Data), Err(MapError::BadAddress));
        assert_eq!(
            t.map(512 * GB, 512 * GB + PAGE, Access::Data),
            Err(MapError::BadAddress)
        );
        t.map(0, PAGE, Access::Code).unwrap();
        // Existing rules can never be replaced, only added to.
        assert_eq!(t.map(0, PAGE, Access::Data), Err(MapError::AlreadyMapped));
        assert_eq!(t.map(0, BLOCK, Access::Data), Err(MapError::AlreadyMapped));
        t.map(BLOCK, 2 * BLOCK, Access::Data).unwrap();
        assert_eq!(
            t.map(BLOCK, BLOCK + PAGE, Access::Code),
            Err(MapError::AlreadyMapped)
        );
        assert_eq!(
            t.map(GB, GB + PAGE, Access::Data),
            Err(MapError::OutOfTables)
        );
    }

    #[test]
    fn the_window_shows_one_page_at_a_time() {
        the_window_shows_one_page_at_a_time_in::<Arm>();
        the_window_shows_one_page_at_a_time_in::<X86>();
    }

    fn the_window_shows_one_page_at_a_time_in<F: Format>() {
        let t = Box::new(Tables::<F, 3>::new());
        t.set_window(5 * PAGE, None).unwrap();
        assert_eq!(t.look_up(5 * PAGE), None);
        t.set_window(5 * PAGE, Some(7 * PAGE)).unwrap();
        let (at, entry) = t.look_up(5 * PAGE + 3).unwrap();
        assert_eq!(at, 7 * PAGE + 3);
        assert_eq!(entry, F::memory(7 * PAGE as u64, Access::Data, false));
        t.audit().unwrap();
        t.set_window(5 * PAGE, Some(8 * PAGE)).unwrap();
        assert_eq!(t.look_up(5 * PAGE).unwrap().0, 8 * PAGE);
        t.set_window(5 * PAGE, None).unwrap();
        assert_eq!(t.look_up(5 * PAGE), None);
        for bad in [PAGE + 1, 512 * GB] {
            assert_eq!(t.set_window(bad, None), Err(MapError::BadAddress));
        }
        assert_eq!(
            t.set_window(5 * PAGE, Some(PAGE + 8)),
            Err(MapError::BadAddress)
        );
        // Never over a block of ordinary kernel memory.
        let t = Box::new(Tables::<F, 3>::new());
        t.map(0, BLOCK, Access::Code).unwrap();
        assert_eq!(t.set_window(0, None), Err(MapError::AlreadyMapped));
    }

    #[test]
    fn program_pages_are_never_writable_and_runnable() {
        let code = program_page(3 * PAGE, ProgramAccess::Code);
        let data = program_page(4 * PAGE, ProgramAccess::Data);
        assert_eq!(check_program_page_in::<Kernel>(code), Ok(3 * PAGE));
        assert_eq!(check_program_page_in::<Kernel>(data), Ok(4 * PAGE));
        let constant = program_page(5 * PAGE, ProgramAccess::ReadOnly);
        assert_eq!(check_program_page_in::<Kernel>(constant), Ok(5 * PAGE));
        assert_ne!(constant & READ_ONLY, 0);
        assert_ne!(constant & NO_PROGRAM_RUN, 0);
        // Code: read-only for everyone, runnable only by the program.
        assert_ne!(code & READ_ONLY, 0);
        assert_eq!(code & NO_PROGRAM_RUN, 0);
        // Data: writable, never runnable.
        assert_eq!(data & READ_ONLY, 0);
        assert_ne!(data & NO_PROGRAM_RUN, 0);
        for entry in [code, data] {
            assert_ne!(entry & FOR_PROGRAMS, 0);
            assert_ne!(entry & NO_KERNEL_RUN, 0);
            assert_ne!(entry & NOT_GLOBAL, 0);
        }
        for (bad, why) in [
            (code & !READ_ONLY, "both writable"),
            (data & !NO_PROGRAM_RUN, "both writable"),
            (code & !NO_KERNEL_RUN, "kernel could run"),
            (data & !NOT_GLOBAL, "every address space"),
            (data & !FOR_PROGRAMS, "unexpected"),
            (data | DEVICE, "unexpected"),
            (0, "both writable"),
        ] {
            assert!(
                check_program_page_in::<Kernel>(bad)
                    .unwrap_err()
                    .contains(why),
                "{why}"
            );
        }
        let link = program_link(9 * PAGE);
        assert_eq!(link_target(link), Some(9 * PAGE));
        assert_eq!(link_target(code), None);
        assert_eq!(link_target(0), None);
        assert_eq!(link_target(link & !NO_KERNEL_RUN_BELOW), None);
    }

    #[test]
    fn program_pages_on_a_pc_are_never_writable_and_runnable() {
        use x86::*;
        let page = |at: usize, access| X86::program_page(at as u64, access);
        let code = page(3 * PAGE, ProgramAccess::Code);
        let data = page(4 * PAGE, ProgramAccess::Data);
        let constant = page(5 * PAGE, ProgramAccess::ReadOnly);
        for (entry, at) in [(code, 3), (data, 4), (constant, 5)] {
            assert_eq!(check_program_page_in::<X86>(entry), Ok(at * PAGE));
            assert_ne!(entry & FOR_PROGRAMS, 0);
            assert_eq!(entry & GLOBAL, 0);
            // Set already, so the processor never changes the entry.
            assert_ne!(entry & ACCESSED, 0);
        }
        assert_eq!(code & (WRITABLE | NO_RUN), 0);
        assert_eq!(
            data & (WRITABLE | NO_RUN | DIRTY),
            WRITABLE | NO_RUN | DIRTY
        );
        assert_eq!(constant & (WRITABLE | NO_RUN), NO_RUN);
        for (bad, why) in [
            (code | WRITABLE, "both writable"),
            (data & !NO_RUN, "both writable"),
            (data | GLOBAL, "every address space"),
            (data & !FOR_PROGRAMS, "unexpected"),
            (data | NO_CACHE, "unexpected"),
            (data & !DIRTY, "unexpected"),
        ] {
            let found = check_program_page_in::<X86>(bad).unwrap_err();
            assert!(found.contains(why), "{why}: {found}");
        }
        let link = X86::program_link(9 * PAGE as u64);
        assert_eq!(link_target_in::<X86>(link), Some(9 * PAGE));
        assert_eq!(link_target_in::<X86>(code), None);
        assert_eq!(link_target_in::<X86>(0), None);
        // A kernel link, as the door's, is not a program's.
        assert_eq!(link_target_in::<X86>(X86::link(9 * PAGE as u64)), None);
    }

    #[test]
    fn program_table_indexes() {
        let at = (5 << 30) | (7 << 21) | (9 << 12) | 0x123;
        assert_eq!([index(at, 1), index(at, 2), index(at, 3)], [5, 7, 9]);
        assert_eq!(index(PROGRAM_END - 1, 1), 511);
    }

    #[test]
    fn the_audit_notices_broken_rules() {
        for (bad, why) in [
            (access_bits(Access::Data) & !NO_KERNEL_RUN, "both writable"),
            (access_bits(Access::Data) | FOR_PROGRAMS, "open to programs"),
            (
                access_bits(Access::Code) & !NO_PROGRAM_RUN,
                "open to programs",
            ),
        ] {
            let t = Box::new(Tables::<Arm, 3>::new());
            t.map(0, PAGE, Access::Code).unwrap();
            t.entry(2, 5)
                .unwrap()
                .store(bad | TABLE_OR_PAGE, Ordering::Relaxed);
            assert!(t.audit().unwrap_err().contains(why));
        }
    }

    #[test]
    fn each_kind_of_access_has_exactly_its_rights_on_a_pc() {
        use x86::*;
        let t = Box::new(Tables::<X86, 3>::new());
        for (i, (access, writable, runnable, device)) in [
            (Access::Code, false, true, false),
            (Access::ReadOnly, false, false, false),
            (Access::Data, true, false, false),
            (Access::Device, true, false, true),
        ]
        .into_iter()
        .enumerate()
        {
            t.map(i * PAGE, (i + 1) * PAGE, access).unwrap();
            let (_, e) = t.look_up(i * PAGE).unwrap();
            assert_eq!(e & WRITABLE != 0, writable, "{access:?}");
            assert_eq!(e & NO_RUN == 0, runnable, "{access:?}");
            assert_eq!(e & (NO_CACHE | WRITE_THROUGH) != 0, device, "{access:?}");
            assert_eq!(e & FOR_PROGRAMS, 0, "open to programs: {access:?}");
            // Forgotten whenever a program's tables are switched in (D121).
            assert_eq!(e & GLOBAL, 0, "kept across switches: {access:?}");
            // A last-level page never has the size bit, which means
            // something else there.
            assert_eq!(e & BIG, 0, "{access:?}");
        }
        t.map(BLOCK, 2 * BLOCK, Access::Data).unwrap();
        assert_ne!(t.look_up(BLOCK).unwrap().1 & BIG, 0);
        t.audit().unwrap();
    }

    #[test]
    fn the_audit_notices_broken_rules_on_a_pc() {
        use x86::*;
        let data = X86::memory(0, Access::Data, false);
        for (bad, why) in [
            (data & !NO_RUN, "both writable"),
            (data | FOR_PROGRAMS, "open to programs"),
            (
                X86::memory(0, Access::Code, false) | WRITABLE,
                "both writable",
            ),
        ] {
            let t = Box::new(Tables::<X86, 3>::new());
            t.map(0, PAGE, Access::Code).unwrap();
            t.entry(2, 5).unwrap().store(bad, Ordering::Relaxed);
            assert!(t.audit().unwrap_err().contains(why), "{why}");
        }
        // A 2 MB block can be broken too.
        let t = Box::new(Tables::<X86, 3>::new());
        t.map(0, BLOCK, Access::Data).unwrap();
        t.entry(1, 0).unwrap().fetch_and(!NO_RUN, Ordering::Relaxed);
        assert!(t.audit().unwrap_err().contains("both writable"));
    }

    #[test]
    fn the_processor_marking_links_as_used_changes_nothing() {
        // The PC's processor sets a bit in every entry it walks through.
        let t = Box::new(Tables::<X86, 3>::new());
        t.map(0, PAGE, Access::Code).unwrap();
        for table in 0..2 {
            t.entry(table, 0)
                .unwrap()
                .fetch_or(x86::ACCESSED, Ordering::Relaxed);
        }
        assert_eq!(t.look_up(5).unwrap().0, 5);
        t.audit().unwrap();
        t.map(PAGE, 2 * PAGE, Access::Data).unwrap();
        assert_eq!(t.look_up(PAGE + 5).unwrap().0, PAGE + 5);
    }

    /// A program's tables, built right, for one processor's format: one
    /// page each of code, data and constants at 1 GB, and on a PC the top
    /// table with its door.
    struct FakeProgram<F: Format> {
        tables: Vec<[u64; ENTRIES]>,
        pages: Vec<(usize, usize, ProgramAccess)>,
        door: Option<u64>,
        format: PhantomData<F>,
    }

    const DOOR_ENTRY: u64 = 0x7777_7003;
    const FRAMES: usize = 0x4000_0000;

    impl<F: Format> FakeProgram<F> {
        fn new(with_door: bool) -> Self {
            let mut p = Self {
                tables: Vec::new(),
                pages: Vec::new(),
                door: with_door.then_some(DOOR_ENTRY),
                format: PhantomData,
            };
            let first = if with_door {
                let top = p.table();
                let first = p.table();
                p.tables[top][0] = p.link(first);
                p.tables[top][511] = DOOR_ENTRY;
                first
            } else {
                p.table()
            };
            let middle = p.table();
            let last = p.table();
            p.tables[first][1] = p.link(middle);
            p.tables[middle][0] = p.link(last);
            let all = [
                ProgramAccess::Code,
                ProgramAccess::Data,
                ProgramAccess::ReadOnly,
            ];
            for (n, access) in all.into_iter().enumerate() {
                let frame = FRAMES + n * PAGE;
                p.tables[last][n] = F::program_page(frame as u64, access);
                p.pages.push((GB + n * PAGE, frame, access));
            }
            p
        }

        fn table(&mut self) -> usize {
            self.tables.push([0; ENTRIES]);
            self.tables.len() - 1
        }

        fn link(&self, table: usize) -> u64 {
            F::program_link(self.address(table) as u64)
        }

        /// The tables: 0 the top, then in the order made. The last one
        /// holds the pages.
        fn last(&self) -> usize {
            self.tables.len() - 1
        }

        fn audit(&mut self) -> Result<(), &'static str> {
            let door = self.door;
            audit_program_tables_in::<F>(self, door)
        }
    }

    impl<F: Format> ProgramTables for FakeProgram<F> {
        fn count(&self) -> usize {
            self.tables.len()
        }
        fn address(&self, table: usize) -> usize {
            0x10_0000 + table * PAGE
        }
        fn entry(&mut self, table: usize, at: usize) -> u64 {
            self.tables[table][at]
        }
        fn expected(&self, address: usize) -> Option<(usize, ProgramAccess)> {
            self.pages
                .iter()
                .find(|p| p.0 == address)
                .map(|&(_, frame, access)| (frame, access))
        }
        fn pages(&self) -> usize {
            self.pages.len()
        }
    }

    /// Every way the tables can be wrong, for one format. Each is
    /// caught, with the reason given.
    fn audit_catches_everything<F: Format>(with_door: bool) {
        let good = || FakeProgram::<F>::new(with_door);
        good().audit().unwrap();
        let page = |n: usize, access| F::program_page((FRAMES + n * PAGE) as u64, access);
        let check = |why: &str, change: &dyn Fn(&mut FakeProgram<F>)| {
            let mut p = good();
            change(&mut p);
            let found = p
                .audit()
                .err()
                .unwrap_or_else(|| panic!("{why:?}: not caught"));
            assert!(found.contains(why), "{why:?}: got {found:?}");
        };
        let last = good().last();
        let middle = last - 1;
        // (a) A frame that is not the program's own.
        check("not the program's own", &|p| {
            p.tables[last][0] = F::program_page(0x5000_0000, ProgramAccess::Code)
        });
        // (b) One of its frames shown twice, in place of another.
        check("not the program's own", &|p| {
            p.tables[last][2] = page(1, ProgramAccess::ReadOnly)
        });
        // (c) The right frame with another part's rules.
        check("rules other than", &|p| {
            p.tables[last][1] = page(1, ProgramAccess::ReadOnly)
        });
        check("rules other than", &|p| {
            p.tables[last][0] = page(0, ProgramAccess::Data)
        });
        // (d) A page where a link belongs: the program's own page would be
        // read as one of its tables.
        check("only links belong", &|p| {
            p.tables[middle][1] = page(1, ProgramAccess::Data)
        });
        // A link where a page belongs: its table would be its memory.
        check("only pages belong", &|p| {
            let link = p.link(last);
            p.tables[last][5] = link;
        });
        // (e) A table reached twice, or a link back up.
        check("linked twice", &|p| {
            let link = p.link(last);
            p.tables[middle][1] = link;
        });
        check("linked twice", &|p| {
            let link = p.link(middle);
            p.tables[last - 1][7] = link;
        });
        check("does not own", &|p| {
            p.tables[middle][1] = F::program_link(0x6000_0000);
        });
        // A page at an address it does not hold, and one it holds missing.
        check("does not hold", &|p| {
            p.tables[last][9] = page(1, ProgramAccess::Data)
        });
        check("not in its tables", &|p| p.tables[last][2] = 0);
        // A table it owns that nothing links to.
        check("not in use", &|p| {
            p.table();
        });
        if with_door {
            check("more than the program and the door", &|p| {
                p.tables[0][5] = DOOR_ENTRY;
            });
            check("the door into the kernel", &|p| {
                p.tables[0][511] = DOOR_ENTRY | 4;
            });
            check("only links belong", &|p| p.tables[0][0] = 0x1003);
        }
    }

    #[test]
    fn the_program_audit_catches_every_broken_table_on_a_pi() {
        audit_catches_everything::<Arm>(false);
    }

    #[test]
    fn the_program_audit_catches_every_broken_table_on_a_pc() {
        audit_catches_everything::<X86>(true);
    }

    #[test]
    fn the_program_audit_follows_only_what_it_can() {
        let mut p = FakeProgram::<Arm>::new(false);
        for _ in 0..MAX_PROGRAM_TABLES {
            p.table();
        }
        assert!(p.audit().unwrap_err().contains("more tables"));
    }
}
