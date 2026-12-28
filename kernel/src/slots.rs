//! Keeps track of which thread slots are in use and by whom. Each slot has
//! its own stack.
use minios_core::executor::ExecHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Free,
    Waiting,
    Running,
    /// The thread is gone, but the processor is still on its stack.
    Leaving,
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    state: State,
    /// How many threads have used this slot. Part of the handle, so a handle
    /// to a thread that is gone never refers to the next one here.
    uses: u32,
}

pub struct Slots<const N: usize> {
    slots: [Slot; N],
}

impl<const N: usize> Slots<N> {
    pub const fn new() -> Self {
        Self {
            slots: [Slot {
                state: State::Free,
                uses: 0,
            }; N],
        }
    }

    /// Takes a free slot for a new thread, which is waiting at first.
    pub fn claim(&mut self) -> Option<(usize, ExecHandle)> {
        for (index, slot) in self.slots.iter_mut().enumerate() {
            // A slot whose counter is used up is retired for good.
            if slot.state != State::Free || slot.uses == u32::MAX {
                continue;
            }
            slot.uses += 1;
            slot.state = State::Waiting;
            let raw = (u64::from(slot.uses) << 32) | index as u64;
            return Some((index, ExecHandle::new(raw)));
        }
        None
    }

    /// The slot of a thread that still exists.
    pub fn find(&self, handle: ExecHandle) -> Option<usize> {
        let index = (handle.get() & u64::from(u32::MAX)) as usize;
        let slot = self.slots.get(index)?;
        let alive = matches!(slot.state, State::Waiting | State::Running);
        (alive && u64::from(slot.uses) == handle.get() >> 32).then_some(index)
    }

    /// Returns whether the thread exists.
    pub fn set_running(&mut self, handle: ExecHandle, running: bool) -> bool {
        let index = self.find(handle);
        match index.and_then(|i| self.slots.get_mut(i)) {
            Some(slot) => {
                slot.state = if running {
                    State::Running
                } else {
                    State::Waiting
                };
                true
            }
            None => false,
        }
    }

    pub fn is_running(&self, handle: ExecHandle) -> Option<bool> {
        let slot = self.slots.get(self.find(handle)?)?;
        Some(slot.state == State::Running)
    }

    /// Ends a thread. Its slot stays taken until `free`.
    pub fn end(&mut self, handle: ExecHandle) -> Option<usize> {
        let index = self.find(handle)?;
        self.slots.get_mut(index)?.state = State::Leaving;
        Some(index)
    }

    /// Makes the slot of an ended thread available again.
    pub fn free(&mut self, index: usize) {
        if let Some(slot) = self.slots.get_mut(index)
            && slot.state == State::Leaving
        {
            slot.state = State::Free;
        }
    }

    /// Whether a thread holds this slot, so its stack is in use.
    #[cfg(feature = "test-programs")]
    pub fn slot_in_use(&self, index: usize) -> bool {
        self.slots
            .get(index)
            .is_some_and(|s| matches!(s.state, State::Waiting | State::Running))
    }

    #[cfg(any(test, feature = "test-threads"))]
    pub fn in_use(&self) -> usize {
        self.slots.iter().filter(|s| s.state != State::Free).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_goes_through_its_life() {
        let mut s = Slots::<2>::new();
        let (a, ha) = s.claim().unwrap();
        assert_eq!(s.is_running(ha), Some(false));
        assert!(s.set_running(ha, true));
        assert_eq!(s.is_running(ha), Some(true));
        assert_eq!(s.end(ha), Some(a));
        // Gone, but its stack is not reusable yet.
        assert_eq!(s.is_running(ha), None);
        let (b, _) = s.claim().unwrap();
        assert_ne!(a, b);
        assert_eq!(s.claim(), None);
        s.free(a);
        assert_eq!(s.claim().unwrap().0, a);
    }

    #[test]
    fn an_old_handle_never_reaches_the_next_thread() {
        let mut s = Slots::<1>::new();
        let (slot, old) = s.claim().unwrap();
        s.end(old);
        s.free(slot);
        let (_, new) = s.claim().unwrap();
        assert_ne!(old, new);
        assert_eq!(s.find(old), None);
        assert!(!s.set_running(old, true));
        assert_eq!(s.end(old), None);
        assert_eq!(s.is_running(new), Some(false));
    }

    #[test]
    fn made_up_handles_and_misplaced_frees_do_nothing() {
        let mut s = Slots::<1>::new();
        for raw in [0, 1, 99, u64::MAX, 1 << 32] {
            assert_eq!(s.find(ExecHandle::new(raw)), None, "{raw:#x}");
        }
        let (slot, h) = s.claim().unwrap();
        s.free(slot); // still alive, so ignored
        s.free(99);
        assert_eq!(s.find(h), Some(slot));
        assert_eq!(s.in_use(), 1);
    }

    #[test]
    fn a_worn_out_slot_is_never_reused() {
        let mut s = Slots::<1>::new();
        s.slots[0].uses = u32::MAX - 1;
        let (slot, h) = s.claim().unwrap();
        s.end(h);
        s.free(slot);
        assert_eq!(s.claim(), None);
    }
}
