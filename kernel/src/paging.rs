//! Builds the page tables: the rules the processor checks on every memory
//! access. This only computes numbers; `arch::memory` switches them on.
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// Physical address `p` is at `KERNEL_BASE + p` for the kernel (D56).
pub const KERNEL_BASE: usize = 0xffff_ff80_0000_0000;

pub const PAGE: usize = 4096;
pub const BLOCK: usize = 2 << 20;
const ENTRIES: usize = 512;

const VALID: u64 = 1;
/// A link to another table, or at the last level a page.
const TABLE_OR_PAGE: u64 = 0b11;
const FOR_PROGRAMS: u64 = 1 << 6;
const READ_ONLY: u64 = 1 << 7;
const SHARED: u64 = 0b11 << 8;
const ACCESSED: u64 = 1 << 10;
const NO_KERNEL_RUN: u64 = 1 << 53;
const NO_PROGRAM_RUN: u64 = 1 << 54;
const ADDRESS: u64 = 0x0000_ffff_ffff_f000;
/// Which memory type in MAIR_EL1 (set in `boot.s`): 0 normal, 1 device.
const DEVICE: u64 = 1 << 2;

/// What the kernel may do with some memory. Programs get nothing, and
/// nothing is both writable and runnable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Code,
    ReadOnly,
    Data,
    Device,
}

impl Access {
    fn bits(self) -> u64 {
        let common = VALID | ACCESSED | SHARED | NO_PROGRAM_RUN;
        common
            | match self {
                Access::Code => READ_ONLY,
                Access::ReadOnly => READ_ONLY | NO_KERNEL_RUN,
                Access::Data => NO_KERNEL_RUN,
                Access::Device => NO_KERNEL_RUN | DEVICE,
            }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapError {
    /// Not aligned to pages, or outside the range the tables cover.
    BadAddress,
    AlreadyMapped,
    OutOfTables,
}

#[repr(C, align(4096))]
struct Table([AtomicU64; ENTRIES]);

/// A fixed set of `N` tables. Table 0 is the top one.
#[repr(C)]
pub struct Tables<const N: usize> {
    tables: [Table; N],
    used: AtomicUsize,
}

impl<const N: usize> Tables<N> {
    pub const fn new() -> Self {
        Self {
            tables: [const { Table([const { AtomicU64::new(0) }; ENTRIES]) }; N],
            used: AtomicUsize::new(1),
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
            ((entry & ADDRESS) as usize).checked_sub(self.physical() & ADDRESS as usize)?;
        (entry & TABLE_OR_PAGE == TABLE_OR_PAGE && offset / PAGE < N).then_some(offset / PAGE)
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
        let address = (self.physical() + new * PAGE) as u64 & ADDRESS;
        entry.store(address | TABLE_OR_PAGE, Ordering::Relaxed);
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
            let (entry, step, kind) = if whole_block {
                (self.entry(level_2, index), BLOCK, 0)
            } else {
                let level_3 = self.descend(level_2, index)?;
                (
                    self.entry(level_3, (at >> 12) % ENTRIES),
                    PAGE,
                    TABLE_OR_PAGE,
                )
            };
            let entry = entry.ok_or(MapError::BadAddress)?;
            if entry.load(Ordering::Relaxed) != 0 {
                return Err(MapError::AlreadyMapped);
            }
            entry.store(from as u64 | access.bits() | kind, Ordering::Relaxed);
            done += step;
        }
        Ok(())
    }

    /// Goes through the finished tables and checks that no memory is both
    /// writable and runnable, and that programs can reach none of it.
    pub fn audit(&self) -> Result<(), &'static str> {
        for table in &self.tables {
            for entry in &table.0 {
                let entry = entry.load(Ordering::Relaxed);
                if entry & VALID == 0 || is_link(entry) {
                    continue;
                }
                if entry & READ_ONLY == 0 && entry & NO_KERNEL_RUN == 0 {
                    return Err("memory that is both writable and runnable");
                }
                if entry & FOR_PROGRAMS != 0 || entry & NO_PROGRAM_RUN == 0 {
                    return Err("kernel memory open to programs");
                }
            }
        }
        Ok(())
    }
}

/// Links have no permission bits of their own; memory always does.
fn is_link(entry: u64) -> bool {
    entry & !ADDRESS == TABLE_OR_PAGE
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: usize = 1 << 30;

    impl<const N: usize> Tables<N> {
        /// Looks an address up the way the processor does.
        fn look_up(&self, at: usize) -> Option<(usize, u64)> {
            let mut table = 0;
            for shift in [30, 21, 12] {
                let entry = self
                    .entry(table, (at >> shift) % ENTRIES)?
                    .load(Ordering::Relaxed);
                if entry & VALID == 0 {
                    return None;
                }
                if shift == 12 || entry & TABLE_OR_PAGE == VALID {
                    let base = (entry & ADDRESS) as usize;
                    return Some((base + at % (1 << shift), entry));
                }
                table = self.follow(entry)?;
            }
            None
        }
    }

    #[test]
    fn mapped_memory_translates_and_everything_else_does_not() {
        let t = Box::new(Tables::<6>::new());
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
        let t = Box::new(Tables::<6>::new());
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
        let t = Box::new(Tables::<3>::new());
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
        let t = Box::new(Tables::<3>::new());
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
    fn the_audit_notices_broken_rules() {
        for (bad, why) in [
            (Access::Data.bits() & !NO_KERNEL_RUN, "both writable"),
            (Access::Data.bits() | FOR_PROGRAMS, "open to programs"),
            (Access::Code.bits() & !NO_PROGRAM_RUN, "open to programs"),
        ] {
            let t = Box::new(Tables::<3>::new());
            t.map(0, PAGE, Access::Code).unwrap();
            t.entry(2, 5)
                .unwrap()
                .store(bad | TABLE_OR_PAGE, Ordering::Relaxed);
            assert!(t.audit().unwrap_err().contains(why));
        }
    }
}
