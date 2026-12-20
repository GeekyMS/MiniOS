use alloc::boxed::Box;

use crate::process::ProcId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueError {
    AlreadyQueued,
    /// The queue's own links are inconsistent: a bug, reported instead of
    /// crashing the kernel.
    Corrupt,
}

struct Node {
    id: ProcId,
    key: u64,
    next: Option<Box<Node>>,
}

/// A hand-written singly linked list of `ProcId`s, ordered either by
/// insertion (`push_back`, for FIFO/RR) or by a sort key (`insert_sorted`,
/// for CFS's vruntime ordering). The queue owns no `ProcessRecord` — it
/// only ever holds `ProcId`, a `Copy` value, so `ProcessTable` remains the
/// single owner of every record.
pub struct ReadyQueue {
    head: Option<Box<Node>>,
    len: usize,
}

impl ReadyQueue {
    pub fn new() -> Self {
        Self { head: None, len: 0 }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn contains(&self, id: ProcId) -> bool {
        self.iter().any(|(queued, _)| queued == id)
    }

    // WHY: walking to the tail is O(n). A tail pointer would make this
    // O(1), but a singly linked list can't hold one without `unsafe` (a
    // raw pointer) or shared ownership (`Rc<RefCell<_>>`) — the mutable
    // borrow that owns `head` can't also be aliased by a tail pointer.
    // MiniOS caps out around a handful of processes, so O(n) is fine.
    pub fn push_back(&mut self, id: ProcId, key: u64) -> Result<(), QueueError> {
        if self.contains(id) {
            return Err(QueueError::AlreadyQueued);
        }
        let mut link = &mut self.head;
        while let Some(node) = link {
            link = &mut node.next;
        }
        *link = Some(Box::new(Node {
            id,
            key,
            next: None,
        }));
        self.len += 1;
        Ok(())
    }

    // WHY: `<=` (not `<`) keeps walking past nodes with an equal key, so
    // a new node lands *after* existing ties. That makes the insert
    // stable: processes with the same vruntime keep FIFO order relative
    // to each other, which is what the CFS-equals-RR test in M4A relies on.
    pub fn insert_sorted(&mut self, id: ProcId, key: u64) -> Result<(), QueueError> {
        if self.contains(id) {
            return Err(QueueError::AlreadyQueued);
        }
        let mut link = &mut self.head;
        while link.as_ref().is_some_and(|node| node.key <= key) {
            let Some(node) = link else {
                return Err(QueueError::Corrupt);
            };
            link = &mut node.next;
        }
        let next = link.take();
        *link = Some(Box::new(Node { id, key, next }));
        self.len += 1;
        Ok(())
    }

    pub fn pop_front(&mut self) -> Option<ProcId> {
        let node = self.head.take()?;
        self.head = node.next;
        self.len -= 1;
        Some(node.id)
    }

    pub fn peek_min_key(&self) -> Option<u64> {
        self.head.as_ref().map(|node| node.key)
    }

    // WHY: the tempting version — `let mut cur = &mut self.head; while let
    // Some(node) = cur { if node.id == id { ... } cur = &mut node.next; }`
    // — doesn't borrow-check. The `while let` pattern borrows through
    // `cur` for the rest of the loop body, so reassigning `cur = &mut
    // node.next` inside that same body needs a second, overlapping mutable
    // borrow. Walking a `&mut Option<Box<Node>>` cursor and re-borrowing
    // through it via `.as_mut()` each iteration (instead of pattern
    // matching into an owned `node`) keeps each borrow's lifetime scoped
    // to a single iteration, so they don't overlap.
    pub fn remove(&mut self, id: ProcId) -> bool {
        let mut link = &mut self.head;
        while link.as_ref().is_some_and(|node| node.id != id) {
            let Some(node) = link else {
                return false;
            };
            link = &mut node.next;
        }
        match link.take() {
            Some(node) => {
                *link = node.next;
                self.len -= 1;
                true
            }
            None => false,
        }
    }

    pub fn iter(&self) -> Iter<'_> {
        Iter {
            next: self.head.as_deref(),
        }
    }
}

impl Default for ReadyQueue {
    fn default() -> Self {
        Self::new()
    }
}

// WHY: the default (derived) Drop for a Box<Node> chain recurses one stack
// frame per node, so dropping a long queue could overflow the stack.
// Taking `next` in a loop instead drops each node without recursing.
impl Drop for ReadyQueue {
    fn drop(&mut self) {
        let mut link = self.head.take();
        while let Some(mut node) = link {
            link = node.next.take();
        }
    }
}

pub struct Iter<'a> {
    next: Option<&'a Node>,
}

impl<'a> Iterator for Iter<'a> {
    type Item = (ProcId, u64);

    fn next(&mut self) -> Option<Self::Item> {
        let node = self.next?;
        self.next = node.next.as_deref();
        Some((node.id, node.key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;

    fn id(n: u32) -> ProcId {
        ProcId::new(n)
    }

    #[test]
    fn push_back_preserves_fifo_order() {
        let mut q = ReadyQueue::new();
        q.push_back(id(1), 0).unwrap();
        q.push_back(id(2), 0).unwrap();
        q.push_back(id(3), 0).unwrap();
        assert_eq!(q.pop_front(), Some(id(1)));
        assert_eq!(q.pop_front(), Some(id(2)));
        assert_eq!(q.pop_front(), Some(id(3)));
        assert_eq!(q.pop_front(), None);
    }

    #[test]
    fn pop_front_on_empty_queue_returns_none() {
        let mut q = ReadyQueue::new();
        assert_eq!(q.pop_front(), None);
    }

    #[test]
    fn duplicate_push_back_is_rejected_and_len_unchanged() {
        let mut q = ReadyQueue::new();
        q.push_back(id(1), 0).unwrap();
        let result = q.push_back(id(1), 0);
        assert_eq!(result, Err(QueueError::AlreadyQueued));
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn remove_head_middle_tail_and_missing() {
        let mut q = ReadyQueue::new();
        q.push_back(id(1), 0).unwrap();
        q.push_back(id(2), 0).unwrap();
        q.push_back(id(3), 0).unwrap();

        assert!(!q.remove(id(99))); // missing
        assert!(q.remove(id(2))); // middle
        assert_eq!(
            q.iter().map(|(i, _)| i).collect::<Vec<_>>(),
            vec![id(1), id(3)]
        );

        assert!(q.remove(id(1))); // head
        assert_eq!(q.iter().map(|(i, _)| i).collect::<Vec<_>>(), vec![id(3)]);

        assert!(q.remove(id(3))); // tail (also the last node)
        assert!(q.is_empty());
        assert!(!q.remove(id(3))); // already gone
    }

    #[test]
    fn insert_sorted_orders_by_key_and_is_stable_on_ties() {
        let mut q = ReadyQueue::new();
        q.insert_sorted(id(1), 30).unwrap();
        q.insert_sorted(id(2), 10).unwrap();
        q.insert_sorted(id(3), 10).unwrap(); // ties with id(2), should land after it
        q.insert_sorted(id(4), 20).unwrap();

        assert_eq!(
            q.iter().map(|(i, _)| i).collect::<Vec<_>>(),
            vec![id(2), id(3), id(4), id(1)]
        );
    }

    #[test]
    fn peek_min_key_reflects_the_head() {
        let mut q = ReadyQueue::new();
        assert_eq!(q.peek_min_key(), None);
        q.insert_sorted(id(1), 50).unwrap();
        q.insert_sorted(id(2), 20).unwrap();
        assert_eq!(q.peek_min_key(), Some(20));
    }

    #[test]
    fn iterative_drop_does_not_overflow_on_a_long_chain() {
        // Built by hand (not via push_back/insert_sorted, both O(n) per
        // call) so constructing the chain itself stays O(n) and this test
        // isolates just what it's testing: that dropping a long chain
        // doesn't overflow the stack.
        let mut head: Option<Box<Node>> = None;
        for n in 0..200_000u32 {
            head = Some(Box::new(Node {
                id: id(n),
                key: 0,
                next: head,
            }));
        }
        let q = ReadyQueue { head, len: 200_000 };
        drop(q); // would stack-overflow with the default recursive Drop
    }
}
