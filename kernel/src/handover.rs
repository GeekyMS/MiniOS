//! What the PC's loader hands the kernel (D111): where the free memory is,
//! the screen the firmware set up (D112), and where the firmware's
//! hardware tables are (ACPI, D130). The loader includes this same
//! file, so both sides agree on the layout. The kernel checks it anyway
//! before using it.

/// "MiniOS03": the layout below, version 3.
pub const MAGIC: u64 = u64::from_le_bytes(*b"MiniOS03");
/// More free pieces than this are dropped: the PC still starts, with less
/// memory.
pub const MAX_RANGES: usize = 64;
/// The most pieces of memory holding the firmware's tables. More are
/// dropped, and tables in them are then not found.
pub const MAX_TABLE_RANGES: usize = 16;
/// The most memory of firmware tables the kernel maps.
const MAX_TABLE_BYTES: u64 = 16 << 20;
const PAGE: u64 = 4096;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handover {
    pub magic: u64,
    /// How many of `ranges` are used.
    pub count: u64,
    /// Free memory, `[start, end)`: whole pages, in order, never touching
    /// or overlapping.
    pub ranges: [[u64; 2]; MAX_RANGES],
    pub screen: Screen,
    /// Where the firmware's tables start (ACPI's RSDP), or 0.
    pub rsdp: u64,
    /// How many of `tables` are used.
    pub table_count: u64,
    /// The memory the firmware keeps its tables in (ACPI's "reclaim"
    /// memory), in the same form as `ranges`. The kernel reads tables only
    /// from here.
    pub tables: [[u64; 2]; MAX_TABLE_RANGES],
}

/// The screen as the firmware left it: memory where each pixel is 32 bits.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    /// Where its memory starts, or 0 if there is no screen.
    pub base: u64,
    /// How many bytes of memory it has.
    pub size: u64,
    pub width: u64,
    pub height: u64,
    /// Pixels from the start of one line to the start of the next.
    pub stride: u64,
    /// Where the colours are in a pixel: 0 red first, 1 blue first.
    pub format: u64,
}

/// The largest screen side MiniOS accepts, in pixels.
const MAX_SIDE: u64 = 8192;
/// The end of what the kernel's half of the addresses can show.
const ADDRESS_LIMIT: u64 = 1 << 39;

impl Screen {
    pub const NONE: Self = Self {
        base: 0,
        size: 0,
        width: 0,
        height: 0,
        stride: 0,
        format: 0,
    };

    /// The memory the screen needs, `[start, end)` in whole pages, if it
    /// makes sense; `None` if there is no screen.
    pub fn memory(&self) -> Result<Option<(u64, u64)>, &'static str> {
        if self.base == 0 {
            return Ok(None);
        }
        if self.format > 1 {
            return Err("its pixels are not laid out in a way MiniOS knows");
        }
        if !(1..=MAX_SIDE).contains(&self.width)
            || !(1..=MAX_SIDE).contains(&self.height)
            || !(self.width..=2 * MAX_SIDE).contains(&self.stride)
        {
            return Err("its size makes no sense");
        }
        // Small numbers, checked above: none of this can overflow.
        let bytes = self.stride * self.height * 4;
        if bytes > self.size || !self.base.is_multiple_of(PAGE) {
            return Err("its memory is not where its size says");
        }
        let end = self
            .base
            .checked_add(bytes.next_multiple_of(PAGE))
            .filter(|&end| end <= ADDRESS_LIMIT)
            .ok_or("its memory is out of reach")?;
        Ok(Some((self.base, end)))
    }
}

impl Handover {
    pub const fn new() -> Self {
        Self {
            magic: MAGIC,
            count: 0,
            ranges: [[0; 2]; MAX_RANGES],
            screen: Screen::NONE,
            rsdp: 0,
            table_count: 0,
            tables: [[0; 2]; MAX_TABLE_RANGES],
        }
    }

    /// Adds free memory, trimmed to whole pages and merged with its
    /// neighbours. Returns false if it had to be dropped for lack of room.
    // Only the loader adds; the kernel checks.
    #[cfg_attr(target_os = "none", allow(dead_code))]
    pub fn add(&mut self, start: u64, end: u64) -> bool {
        add_range(&mut self.ranges, &mut self.count, start, end, false)
    }

    /// Adds memory holding firmware tables, grown to whole pages: tables
    /// need not start or end on one.
    #[cfg_attr(target_os = "none", allow(dead_code))]
    pub fn add_tables(&mut self, start: u64, end: u64) -> bool {
        add_range(&mut self.tables, &mut self.table_count, start, end, true)
    }

    /// The memory holding firmware tables, if well-formed: whole pages, in
    /// order, apart from free memory and the screen, and not too much.
    pub fn firmware_tables(&self) -> Result<&[[u64; 2]], &'static str> {
        let ranges = self.check()?;
        let tables = self
            .tables
            .get(..self.table_count as usize)
            .ok_or("the loader listed too many firmware tables")?;
        check_list(tables).map_err(|_| "the loader listed firmware tables badly")?;
        let total = tables
            .iter()
            .map(|r| r[1] - r[0])
            .fold(0_u64, u64::saturating_add);
        if total > MAX_TABLE_BYTES || tables.iter().any(|r| r[1] > ADDRESS_LIMIT) {
            return Err("the firmware's tables are too big or out of reach");
        }
        let screen = self.screen.memory().ok().flatten();
        let clash = |t: &[u64; 2]| {
            ranges.iter().any(|r| t[0] < r[1] && r[0] < t[1])
                || screen.is_some_and(|(start, end)| t[0] < end && start < t[1])
        };
        if tables.iter().any(clash) {
            return Err("the loader put firmware tables in free memory");
        }
        Ok(tables)
    }

    /// The free memory, if this is a well-formed handover.
    pub fn check(&self) -> Result<&[[u64; 2]], &'static str> {
        if self.magic != MAGIC {
            return Err("the loader is from another version of MiniOS");
        }
        let ranges = self
            .ranges
            .get(..self.count as usize)
            .ok_or("the loader listed too much memory")?;
        check_list(ranges)?;
        // WHY: the screen's memory is mapped for the kernel. If it covered
        // free memory, programs' memory would come into the kernel's view.
        if let Ok(Some((start, end))) = self.screen.memory()
            && ranges.iter().any(|r| start < r[1] && r[0] < end)
        {
            return Err("the loader put the screen in free memory");
        }
        Ok(ranges)
    }
}

/// Adds `[start, end)` to the first `count` of `ranges`, kept in order and
/// merged with its neighbours: trimmed to whole pages, or grown to them if
/// `grow`. Returns false if it had to be dropped for lack of room.
fn add_range(ranges: &mut [[u64; 2]], count: &mut u64, start: u64, end: u64, grow: bool) -> bool {
    let (start, end) = if grow {
        (
            Some(start / PAGE * PAGE),
            end.checked_next_multiple_of(PAGE),
        )
    } else {
        (
            start.checked_next_multiple_of(PAGE),
            Some(end / PAGE * PAGE),
        )
    };
    let (Some(start), Some(end)) = (start, end) else {
        return true;
    };
    if start >= end {
        return true;
    }
    let used = (*count as usize).min(ranges.len());
    // Everything that touches or overlaps the new piece joins it.
    let first = ranges[..used].partition_point(|r| r[1] < start);
    let last = ranges[..used].partition_point(|r| r[0] <= end);
    let (mut start, mut end) = (start, end);
    if first < last {
        start = start.min(ranges[first][0]);
        end = end.max(ranges[last - 1][1]);
    }
    let after = used - last;
    let new_used = first + 1 + after;
    if new_used > ranges.len() {
        return false;
    }
    ranges.copy_within(last..used, first + 1);
    ranges[first] = [start, end];
    for unused in &mut ranges[new_used..used.max(new_used)] {
        *unused = [0; 2];
    }
    *count = new_used as u64;
    true
}

/// Whole pages, in order, never touching or overlapping.
fn check_list(ranges: &[[u64; 2]]) -> Result<(), &'static str> {
    let mut previous_end = None;
    for &[start, end] in ranges {
        if start % PAGE != 0 || end % PAGE != 0 || start >= end {
            return Err("the loader listed memory that is not whole pages");
        }
        if previous_end.is_some_and(|p| start <= p) {
            return Err("the loader listed memory out of order");
        }
        previous_end = Some(end);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(h: &Handover) -> Vec<[u64; 2]> {
        h.check().unwrap().to_vec()
    }

    #[test]
    fn pieces_are_trimmed_sorted_and_merged() {
        let mut h = Handover::new();
        assert!(h.add(0x5000, 0x8000));
        assert!(h.add(0x1001, 0x3fff)); // trimmed to 0x2000..0x3000
        assert!(h.add(0x9000, 0x9000)); // empty
        assert!(h.add(0xa000, 0xa800)); // less than a page
        assert_eq!(list(&h), [[0x2000, 0x3000], [0x5000, 0x8000]]);
        assert!(h.add(0x3000, 0x5000)); // touches both
        assert_eq!(list(&h), [[0x2000, 0x8000]]);
        assert!(h.add(0x1000, 0x9000)); // covers everything
        assert_eq!(list(&h), [[0x1000, 0x9000]]);
        assert!(h.add(u64::MAX - 10, u64::MAX));
        assert_eq!(list(&h), [[0x1000, 0x9000]]);
    }

    #[test]
    fn a_full_list_drops_new_pieces_but_stays_valid() {
        let mut h = Handover::new();
        for i in 0..MAX_RANGES as u64 {
            assert!(h.add(i * 0x10000, i * 0x10000 + 0x1000));
        }
        assert!(!h.add(0x10_0000_0000, 0x10_0000_1000));
        // Growing an existing piece still works.
        assert!(h.add(0x1000, 0x2000));
        assert_eq!(h.check().unwrap().len(), MAX_RANGES);
        // So does merging two into one, which frees a place.
        assert!(h.add(0x1000, 0x10000));
        assert!(h.add(0x10_0000_0000, 0x10_0000_1000));
        assert_eq!(h.check().unwrap().len(), MAX_RANGES);
    }

    #[test]
    fn a_broken_handover_is_refused() {
        let mut h = Handover::new();
        h.add(0x1000, 0x3000);
        h.add(0x5000, 0x6000);
        let good = h;
        for (change, why) in [
            (
                (|h: &mut Handover| h.magic = 0) as fn(&mut Handover),
                "another version",
            ),
            (|h| h.count = MAX_RANGES as u64 + 1, "too much"),
            (|h| h.ranges[0] = [0x1000, 0x1800], "whole pages"),
            (|h| h.ranges[0] = [0x3000, 0x3000], "whole pages"),
            (|h| h.ranges[1] = [0x2000, 0x4000], "out of order"),
            (
                |h| {
                    h.screen = Screen {
                        base: 0x5000,
                        size: 0x1000,
                        width: 32,
                        height: 32,
                        stride: 32,
                        format: 0,
                    }
                },
                "screen in free memory",
            ),
            (|h| h.ranges[1] = [0x3000, 0x4000], "out of order"),
        ] {
            let mut h = good;
            change(&mut h);
            assert!(h.check().unwrap_err().contains(why), "{why}");
        }
        let mut h = good;
        h.count = 0;
        assert_eq!(h.check().unwrap(), &[] as &[[u64; 2]]);
    }

    #[test]
    fn a_screen_is_checked_before_use() {
        let good = Screen {
            base: 0x8000_0000,
            size: 0x40_0000,
            width: 1280,
            height: 800,
            stride: 1280,
            format: 1,
        };
        assert_eq!(good.memory(), Ok(Some((0x8000_0000, 0x803e_8000))));
        assert_eq!(Screen::NONE.memory(), Ok(None));
        for (change, why) in [
            (
                (|s: &mut Screen| s.format = 2) as fn(&mut Screen),
                "laid out",
            ),
            (|s| s.width = 0, "size"),
            (|s| s.height = MAX_SIDE + 1, "size"),
            (|s| s.stride = 1279, "size"),
            (|s| s.size = 0x1000, "not where"),
            (|s| s.base = 0x8000_0004, "not where"),
            (|s| s.base = ADDRESS_LIMIT - 0x1000, "out of reach"),
            (|s| s.base = !0xfff, "out of reach"),
        ] {
            let mut screen = good;
            change(&mut screen);
            let found = screen.memory().unwrap_err();
            assert!(found.contains(why), "{why}: {found}");
        }
    }

    #[test]
    fn firmware_tables_are_grown_to_pages_and_checked() {
        let mut h = Handover::new();
        h.add(0x10_0000, 0x20_0000);
        assert!(h.add_tables(0x7f_e123, 0x7f_f456));
        assert!(h.add_tables(0x7f_f456, 0x80_0010));
        assert_eq!(h.firmware_tables().unwrap(), &[[0x7f_e000, 0x80_1000]]);
        let good = h;
        for (change, why) in [
            (
                (|h: &mut Handover| h.table_count = MAX_TABLE_RANGES as u64 + 1)
                    as fn(&mut Handover),
                "too many",
            ),
            (|h| h.tables[0] = [0x7f_e000, 0x7f_e800], "badly"),
            (|h| h.tables[0] = [0x18_0000, 0x18_1000], "free memory"),
            (|h| h.tables[0] = [0x10_0000, 0x200_0000], "too big"),
            (
                |h| h.tables[0] = [ADDRESS_LIMIT, ADDRESS_LIMIT + 0x1000],
                "out of reach",
            ),
            (
                |h| {
                    h.add_tables(0x9000, 0xa000);
                    h.tables.swap(0, 1);
                },
                "badly",
            ),
            (
                |h| {
                    h.screen = Screen {
                        base: 0x7f_e000,
                        size: 0x1000,
                        width: 32,
                        height: 32,
                        stride: 32,
                        format: 0,
                    }
                },
                "free memory",
            ),
            (|h| h.magic = 0, "another version"),
        ] {
            let mut h = good;
            change(&mut h);
            let found = h.firmware_tables().unwrap_err();
            assert!(found.contains(why), "{why}: {found}");
        }
        // A full list drops new pieces and stays valid.
        let mut h = Handover::new();
        for i in 0..MAX_TABLE_RANGES as u64 {
            assert!(h.add_tables(i * 0x10000, i * 0x10000 + 1));
        }
        assert!(!h.add_tables(0x10_0000_0000, 0x10_0000_0001));
        assert_eq!(h.firmware_tables().unwrap().len(), MAX_TABLE_RANGES);
    }
}
