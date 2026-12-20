use alloc::collections::BTreeMap;
use alloc::string::String;

use crate::process::{Backend, ProcId, ProcessRecord, nice_to_weight};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableError {
    IdOverflow,
    InvalidNice,
    /// The table is at its limit. Exited processes count until removed.
    TooManyProcesses,
    NameTooLong,
}

/// How many processes can exist at once unless the caller picks a limit.
pub const DEFAULT_MAX_PROCESSES: usize = 256;
/// With the process limit, this bounds how much memory the table can use.
pub const MAX_NAME_BYTES: usize = 64;

/// Owns every `ProcessRecord` in the system, including each record's
/// backend handle. `ReadyQueue` only ever refers to a record by `ProcId`,
/// so this is the single owner.
pub struct ProcessTable {
    records: BTreeMap<ProcId, ProcessRecord>,
    next_id: u32,
    max: usize,
}

impl ProcessTable {
    pub fn new() -> Self {
        Self {
            records: BTreeMap::new(),
            next_id: 1,
            max: DEFAULT_MAX_PROCESSES,
        }
    }

    /// Change the limit. Processes already over a lower limit stay.
    pub fn set_max(&mut self, max: usize) {
        self.max = max;
    }

    /// Whether a process like this could be inserted now; returns its
    /// weight. Lets callers check before doing anything costly.
    // WHY: without a limit, one program could create processes until the
    // kernel runs out of memory (attack C5 in SECURITY.md).
    pub fn check_insert(&self, name: &str, nice: i8) -> Result<u32, TableError> {
        if name.len() > MAX_NAME_BYTES {
            return Err(TableError::NameTooLong);
        }
        let weight = nice_to_weight(nice).ok_or(TableError::InvalidNice)?;
        if self.records.len() >= self.max {
            return Err(TableError::TooManyProcesses);
        }
        if self.next_id == u32::MAX {
            return Err(TableError::IdOverflow);
        }
        Ok(weight)
    }

    pub fn insert(
        &mut self,
        name: impl Into<String>,
        nice: i8,
        backend: Backend,
    ) -> Result<ProcId, TableError> {
        // Validate before consuming an id, so a rejected insert doesn't
        // burn one.
        let name = name.into();
        let weight = self.check_insert(&name, nice)?;
        let id = ProcId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).ok_or(TableError::IdOverflow)?;
        let record = ProcessRecord::new(id, name, nice, weight, backend);
        self.records.insert(id, record);
        Ok(id)
    }

    pub fn get(&self, id: ProcId) -> Option<&ProcessRecord> {
        self.records.get(&id)
    }

    pub fn get_mut(&mut self, id: ProcId) -> Option<&mut ProcessRecord> {
        self.records.get_mut(&id)
    }

    pub fn remove(&mut self, id: ProcId) -> Option<ProcessRecord> {
        self.records.remove(&id)
    }

    pub fn list(&self) -> impl Iterator<Item = &ProcessRecord> {
        self.records.values()
    }
}

impl Default for ProcessTable {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::ProcState;
    use alloc::vec;
    use alloc::vec::Vec;

    fn backend() -> Backend {
        Backend::Simulated {
            burst_ms: 100,
            remaining_ms: 100,
        }
    }

    #[test]
    fn ids_are_monotonic_and_never_reused_after_remove() {
        let mut t = ProcessTable::new();
        let a = t.insert("a", 0, backend()).unwrap();
        let b = t.insert("b", 0, backend()).unwrap();
        assert!(b.get() > a.get());

        t.remove(a);
        let c = t.insert("c", 0, backend()).unwrap();
        assert!(c.get() > b.get());
        assert_ne!(c, a);
    }

    #[test]
    fn get_and_remove_of_unknown_id_return_none() {
        let mut t = ProcessTable::new();
        let real = t.insert("a", 0, backend()).unwrap();
        t.remove(real);
        assert!(t.get(real).is_none());
        assert!(t.remove(real).is_none());
    }

    #[test]
    fn list_is_ordered_by_id() {
        let mut t = ProcessTable::new();
        let a = t.insert("a", 0, backend()).unwrap();
        let b = t.insert("b", 0, backend()).unwrap();
        let c = t.insert("c", 0, backend()).unwrap();
        let ids: Vec<_> = t.list().map(|r| r.id).collect();
        assert_eq!(ids, vec![a, b, c]);
    }

    #[test]
    fn out_of_range_nice_is_rejected_without_consuming_an_id() {
        let mut t = ProcessTable::new();
        assert_eq!(
            t.insert("bad", 100, backend()),
            Err(TableError::InvalidNice)
        );
        let a = t.insert("a", 0, backend()).unwrap();
        assert_eq!(a.get(), 1);
    }

    #[test]
    fn record_weight_comes_from_nice() {
        let mut t = ProcessTable::new();
        let hi = t.insert("hi", -5, backend()).unwrap();
        let lo = t.insert("lo", 5, backend()).unwrap();
        assert!(t.get(hi).unwrap().weight > t.get(lo).unwrap().weight);
    }

    #[test]
    fn new_record_starts_ready() {
        let mut t = ProcessTable::new();
        let a = t.insert("a", 0, backend()).unwrap();
        assert_eq!(t.get(a).unwrap().state, ProcState::Ready);
    }
}
