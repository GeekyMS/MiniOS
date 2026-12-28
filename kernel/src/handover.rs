//! What the PC's loader hands the kernel (D111): where the free memory is.
//! The loader includes this same file, so both sides agree on the layout.
//! The kernel checks it anyway before using it.

/// "MiniOS01": the layout below, version 1.
pub const MAGIC: u64 = u64::from_le_bytes(*b"MiniOS01");
/// More free pieces than this are dropped: the PC still starts, with less
/// memory.
pub const MAX_RANGES: usize = 64;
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
}

impl Handover {
    pub const fn new() -> Self {
        Self {
            magic: MAGIC,
            count: 0,
            ranges: [[0; 2]; MAX_RANGES],
        }
    }

    /// Adds free memory, trimmed to whole pages and merged with its
    /// neighbours. Returns false if it had to be dropped for lack of room.
    pub fn add(&mut self, start: u64, end: u64) -> bool {
        let (Some(start), end) = (start.checked_next_multiple_of(PAGE), end / PAGE * PAGE) else {
            return true;
        };
        if start >= end {
            return true;
        }
        let used = (self.count as usize).min(MAX_RANGES);
        // Everything that touches or overlaps the new piece joins it.
        let first = self.ranges[..used].partition_point(|r| r[1] < start);
        let last = self.ranges[..used].partition_point(|r| r[0] <= end);
        let (mut start, mut end) = (start, end);
        if first < last {
            start = start.min(self.ranges[first][0]);
            end = end.max(self.ranges[last - 1][1]);
        }
        let after = used - last;
        let new_used = first + 1 + after;
        if new_used > MAX_RANGES {
            return false;
        }
        self.ranges.copy_within(last..used, first + 1);
        self.ranges[first] = [start, end];
        for unused in &mut self.ranges[new_used..used.max(new_used)] {
            *unused = [0; 2];
        }
        self.count = new_used as u64;
        true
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
        Ok(ranges)
    }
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
}
