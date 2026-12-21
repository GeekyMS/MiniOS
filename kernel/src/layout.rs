//! Where a program's memory goes (D70). Only arithmetic: the random numbers
//! come in as arguments.
use core::ops::Range;

use crate::paging::{PAGE, PROGRAM_END};

/// Each part of a program gets its own gigabyte of addresses.
const SLOT: usize = 1 << 30;
const SLOTS: usize = PROGRAM_END / SLOT;
const PAGES_PER_SLOT: usize = SLOT / PAGE;
/// The most extra memory a program can ever ask for.
pub const MAX_EXTRA: usize = SLOT / 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub code: usize,
    /// The unmapped page right below the stack.
    pub stack_guard: usize,
    pub stack_top: usize,
    /// Where extra memory starts. It grows upwards.
    pub extra: usize,
}

impl Layout {
    /// Picks a place for each part. Slot 0 is never used, so small numbers,
    /// such as a null pointer, are never a program's memory.
    pub fn choose(random: [u64; 6], code_pages: usize, stack_pages: usize) -> Option<Self> {
        let [a, b, c, code_at, stack_at, extra_at] = random;
        let slot = |r: u64| 1 + (r % (SLOTS as u64 - 1)) as usize;
        let next = |s: usize| if s == SLOTS - 1 { 1 } else { s + 1 };
        let code_slot = slot(a);
        let mut stack_slot = slot(b);
        if stack_slot == code_slot {
            stack_slot = next(stack_slot);
        }
        let mut extra_slot = slot(c);
        while extra_slot == code_slot || extra_slot == stack_slot {
            extra_slot = next(extra_slot);
        }
        let offset = |r: u64, room: usize| (r % room as u64) as usize * PAGE;

        let code_room = PAGES_PER_SLOT.checked_sub(code_pages)?.checked_add(1)?;
        let stack_room = PAGES_PER_SLOT.checked_sub(stack_pages.checked_add(1)?)? + 1;
        let stack_guard = stack_slot * SLOT + offset(stack_at, stack_room);
        Some(Self {
            code: code_slot * SLOT + offset(code_at, code_room),
            stack_guard,
            stack_top: stack_guard + (stack_pages + 1) * PAGE,
            // In the lower half of its slot, so it can grow by `MAX_EXTRA`.
            extra: extra_slot * SLOT + offset(extra_at, PAGES_PER_SLOT / 2),
        })
    }
}

/// The addresses a program means by `length` bytes at `address`, if they
/// could be its memory at all.
pub fn program_range(address: u64, length: u64) -> Option<Range<usize>> {
    let start = usize::try_from(address).ok()?;
    let end = start.checked_add(usize::try_from(length).ok()?)?;
    (end <= PROGRAM_END).then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn random(seed: &mut u64) -> [u64; 6] {
        core::array::from_fn(|_| {
            *seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            *seed
        })
    }

    fn check(l: &Layout, code_pages: usize) {
        let slot = |a: usize| a / SLOT;
        let slots = [slot(l.code), slot(l.stack_guard), slot(l.extra)];
        assert!(slots.iter().all(|&s| (1..SLOTS).contains(&s)), "{l:x?}");
        assert!(slots[0] != slots[1] && slots[1] != slots[2] && slots[0] != slots[2]);
        assert_eq!(slot(l.code + code_pages * PAGE - 1), slots[0], "{l:x?}");
        assert_eq!(slot(l.stack_top - 1), slots[1], "{l:x?}");
        assert_eq!(slot(l.extra + MAX_EXTRA - 1), slots[2], "{l:x?}");
        for a in [l.code, l.stack_guard, l.stack_top, l.extra] {
            assert!(a.is_multiple_of(PAGE));
        }
    }

    #[test]
    fn parts_never_overlap_and_stay_in_bounds() {
        let mut seed = 1;
        for _ in 0..10_000 {
            let l = Layout::choose(random(&mut seed), 3, 4).unwrap();
            check(&l, 3);
            assert_eq!(l.stack_top - l.stack_guard, 5 * PAGE);
        }
        // Equal or extreme random numbers still give separate slots.
        for r in [0, 510, 511, u64::MAX, u64::MAX - 1] {
            check(&Layout::choose([r; 6], 1, 1).unwrap(), 1);
        }
        let full = Layout::choose([u64::MAX; 6], PAGES_PER_SLOT, 1).unwrap();
        check(&full, PAGES_PER_SLOT);
        assert_eq!(Layout::choose([0; 6], PAGES_PER_SLOT + 1, 1), None);
        assert_eq!(Layout::choose([0; 6], 1, PAGES_PER_SLOT), None);
        assert_eq!(Layout::choose([0; 6], 1, usize::MAX), None);
    }

    #[test]
    fn places_are_spread_out() {
        let mut seed = 7;
        let mut codes: Vec<usize> = (0..1000)
            .map(|_| Layout::choose(random(&mut seed), 1, 1).unwrap().code)
            .collect();
        codes.sort();
        codes.dedup();
        assert_eq!(codes.len(), 1000, "two programs at the same place");
        let low = codes.iter().filter(|&&c| c < PROGRAM_END / 2).count();
        assert!((400..600).contains(&low), "{low} of 1000 in the lower half");
    }

    #[test]
    fn only_program_addresses_make_a_range() {
        assert_eq!(program_range(4096, 10), Some(4096..4106));
        assert_eq!(program_range(0, 0), Some(0..0));
        let end = PROGRAM_END as u64;
        assert_eq!(
            program_range(end - 10, 10),
            Some(PROGRAM_END - 10..PROGRAM_END)
        );
        for (address, length) in [
            (end - 10, 11),
            (end, 1),
            (0xffff_ff80_0008_0000, 16),
            (u64::MAX - 4, 10),
            (4096, u64::MAX),
        ] {
            assert_eq!(program_range(address, length), None, "{address:#x}");
        }
    }
}
