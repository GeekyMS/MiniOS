use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::process::ProcId;
use crate::ready_queue::QueueError;

#[derive(Debug, Clone, Copy)]
struct Entry {
    key: u64,
    /// Arrival counter. Breaks ties between equal keys in arrival order, so
    /// the heap is stable.
    seq: u64,
    id: ProcId,
}

impl Entry {
    fn order(&self) -> (u64, u64) {
        (self.key, self.seq)
    }
}

/// A binary min-heap of `ProcId`s ordered by `(key, arrival order)`, with a
/// position index so any id can be removed without searching. Each of the
/// O(log n) swaps also updates the index, itself O(log n), so a push or a
/// removal costs O(log² n) (D125). With at most 256 processes that is a
/// few dozen steps.
///
/// WHY: a plain `BinaryHeap` can only remove the minimum. Suspending or
/// exiting a queued process removes from the middle, so the heap tracks
/// where each id sits (`pos`) and every swap keeps that map in sync. That
/// avoids lazy deletion, which would leave stale entries behind.
#[derive(Debug, Default)]
pub struct IndexedHeap {
    entries: Vec<Entry>,
    pos: BTreeMap<ProcId, usize>,
    next_seq: u64,
}

impl IndexedHeap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, id: ProcId) -> bool {
        self.pos.contains_key(&id)
    }

    pub fn push(&mut self, id: ProcId, key: u64) -> Result<(), QueueError> {
        if self.contains(id) {
            return Err(QueueError::AlreadyQueued);
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        self.entries.push(Entry { key, seq, id });
        let idx = self.entries.len() - 1;
        self.pos.insert(id, idx);
        self.sift_up(idx);
        Ok(())
    }

    /// The id and key with the smallest `(key, arrival)`, without removing it.
    pub fn peek_min(&self) -> Option<(ProcId, u64)> {
        self.entries.first().map(|e| (e.id, e.key))
    }

    pub fn pop_min(&mut self) -> Option<(ProcId, u64)> {
        self.remove_at(0).map(|e| (e.id, e.key))
    }

    /// Remove `id` wherever it sits. Returns whether it was present.
    pub fn remove(&mut self, id: ProcId) -> bool {
        match self.pos.get(&id) {
            Some(&idx) => self.remove_at(idx).is_some(),
            None => false,
        }
    }

    /// All entries in pick order (smallest first). O(n log n): meant for
    /// inspection and invariant checks, not the scheduling hot path.
    pub fn sorted(&self) -> Vec<(ProcId, u64)> {
        let mut v = self.entries.clone();
        v.sort_by_key(Entry::order);
        v.into_iter().map(|e| (e.id, e.key)).collect()
    }

    /// Checks the heap property and that the position index matches.
    pub fn check(&self) -> Result<(), String> {
        if self.pos.len() != self.entries.len() {
            return Err(format!(
                "heap: {} entries but {} positions",
                self.entries.len(),
                self.pos.len()
            ));
        }
        for (i, e) in self.entries.iter().enumerate() {
            if self.pos.get(&e.id) != Some(&i) {
                return Err(format!("heap: position of {} is wrong", e.id));
            }
            if i > 0 && e.order() < self.entries[(i - 1) / 2].order() {
                return Err(format!("heap: entry {i} is smaller than its parent"));
            }
        }
        Ok(())
    }

    fn remove_at(&mut self, idx: usize) -> Option<Entry> {
        let last = self.entries.len().checked_sub(1)?;
        if idx > last {
            return None;
        }
        self.swap(idx, last);
        let removed = self.entries.pop()?;
        self.pos.remove(&removed.id);
        // The entry swapped into `idx` came from the bottom of the heap, so
        // it may belong higher up or lower down; only one of these moves it.
        if idx < self.entries.len() && !self.sift_up(idx) {
            self.sift_down(idx);
        }
        Some(removed)
    }

    fn swap(&mut self, a: usize, b: usize) {
        self.entries.swap(a, b);
        self.pos.insert(self.entries[a].id, a);
        self.pos.insert(self.entries[b].id, b);
    }

    /// Returns whether the entry moved.
    fn sift_up(&mut self, mut i: usize) -> bool {
        let start = i;
        while i > 0 {
            let parent = (i - 1) / 2;
            if self.entries[i].order() < self.entries[parent].order() {
                self.swap(i, parent);
                i = parent;
            } else {
                break;
            }
        }
        i != start
    }

    fn sift_down(&mut self, mut i: usize) {
        loop {
            let (l, r) = (2 * i + 1, 2 * i + 2);
            let mut smallest = i;
            if l < self.entries.len() && self.entries[l].order() < self.entries[smallest].order() {
                smallest = l;
            }
            if r < self.entries.len() && self.entries[r].order() < self.entries[smallest].order() {
                smallest = r;
            }
            if smallest == i {
                return;
            }
            self.swap(i, smallest);
            i = smallest;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn id(n: u32) -> ProcId {
        ProcId::new(n)
    }

    fn ids(h: &IndexedHeap) -> Vec<ProcId> {
        h.sorted().into_iter().map(|(i, _)| i).collect()
    }

    #[test]
    fn pops_in_key_order() {
        let mut h = IndexedHeap::new();
        h.push(id(1), 30).unwrap();
        h.push(id(2), 10).unwrap();
        h.push(id(3), 20).unwrap();
        assert_eq!(h.pop_min(), Some((id(2), 10)));
        assert_eq!(h.pop_min(), Some((id(3), 20)));
        assert_eq!(h.pop_min(), Some((id(1), 30)));
        assert_eq!(h.pop_min(), None);
    }

    #[test]
    fn equal_keys_come_out_in_arrival_order() {
        let mut h = IndexedHeap::new();
        for n in 1..=8 {
            h.push(id(n), 5).unwrap();
        }
        let popped: Vec<ProcId> = core::iter::from_fn(|| h.pop_min().map(|(i, _)| i)).collect();
        assert_eq!(popped, (1..=8).map(id).collect::<Vec<_>>());
    }

    #[test]
    fn duplicate_push_is_rejected_and_len_unchanged() {
        let mut h = IndexedHeap::new();
        h.push(id(1), 1).unwrap();
        assert_eq!(h.push(id(1), 2), Err(QueueError::AlreadyQueued));
        assert_eq!(h.len(), 1);
    }

    #[test]
    fn peek_min_matches_pop_without_removing() {
        let mut h = IndexedHeap::new();
        assert_eq!(h.peek_min(), None);
        h.push(id(1), 50).unwrap();
        h.push(id(2), 20).unwrap();
        assert_eq!(h.peek_min(), Some((id(2), 20)));
        assert_eq!(h.len(), 2);
    }

    #[test]
    fn remove_works_for_root_middle_last_and_missing() {
        let mut h = IndexedHeap::new();
        for n in 1..=7 {
            h.push(id(n), u64::from(n) * 10).unwrap();
        }
        assert!(h.remove(id(1))); // root
        h.check().unwrap();
        assert!(h.remove(id(4))); // middle
        h.check().unwrap();
        assert!(h.remove(id(7))); // last
        h.check().unwrap();
        assert!(!h.remove(id(99))); // missing
        assert!(!h.remove(id(1))); // already gone
        assert_eq!(ids(&h), vec![id(2), id(3), id(5), id(6)]);
    }

    #[test]
    fn removed_id_can_be_pushed_again() {
        let mut h = IndexedHeap::new();
        h.push(id(1), 10).unwrap();
        h.remove(id(1));
        assert!(!h.contains(id(1)));
        h.push(id(1), 5).unwrap();
        assert_eq!(h.peek_min(), Some((id(1), 5)));
    }

    #[test]
    fn behaves_like_a_sorted_list_over_random_operations() {
        // Deterministic pseudo-random sequence (a small LCG) so a failure is
        // reproducible. The model is a Vec kept sorted by (key, arrival).
        let mut state: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            state >> 33
        };

        let mut heap = IndexedHeap::new();
        let mut model: Vec<(u64, u64, ProcId)> = Vec::new(); // (key, seq, id)
        let mut seq = 0;

        for step in 0..5_000 {
            match next() % 3 {
                0 => {
                    let pid = id((next() % 40) as u32);
                    let key = next() % 20; // small range: plenty of ties
                    let res = heap.push(pid, key);
                    if model.iter().any(|m| m.2 == pid) {
                        assert_eq!(res, Err(QueueError::AlreadyQueued), "step {step}");
                    } else {
                        assert_eq!(res, Ok(()), "step {step}");
                        model.push((key, seq, pid));
                        seq += 1;
                    }
                }
                1 => {
                    let expected = model.iter().min().copied();
                    if let Some(e) = expected {
                        model.retain(|m| m.2 != e.2);
                    }
                    assert_eq!(heap.pop_min(), expected.map(|e| (e.2, e.0)), "step {step}");
                }
                _ => {
                    let pid = id((next() % 40) as u32);
                    let had = model.iter().any(|m| m.2 == pid);
                    model.retain(|m| m.2 != pid);
                    assert_eq!(heap.remove(pid), had, "step {step}");
                }
            }
            heap.check().unwrap_or_else(|e| panic!("step {step}: {e}"));
            assert_eq!(heap.len(), model.len());
            let mut sorted = model.clone();
            sorted.sort();
            let expected: Vec<ProcId> = sorted.iter().map(|m| m.2).collect();
            assert_eq!(ids(&heap), expected, "step {step}");
        }
    }
}
