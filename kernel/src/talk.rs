//! Talking points: how programs send each other messages (D80, D81, D87).
//! A caller's message waits here until the program serving the point takes
//! it, and the answer waits here until the caller takes it. Programs never
//! share memory: each side's thread copies in and out of its own.
use alloc::collections::VecDeque;
use alloc::vec::Vec;

use minios_core::process::ProcId;

use crate::arch::lock::Lock;
use crate::requests::Refusal;
use crate::threads;

/// The most talking points there can be. Only the kernel makes them (D88).
const MAX_POINTS: usize = 16;

pub struct Message {
    pub caller: usize,
    /// Which of the caller's calls it is, so that an answer that comes too
    /// late can never be taken for the answer to a later call (D106).
    pub call: u64,
    /// The number on the ticket it came through, stamped by the kernel.
    pub badge: u64,
    pub bytes: Vec<u8>,
}

/// An answer: its bytes, and the number to stamp on a ticket for the
/// caller, if the server hands one over (D87).
pub type Answer = Result<(Vec<u8>, Option<u64>), Refusal>;

struct Point {
    /// Until the program serving it ends.
    open: bool,
    /// The thread serving it, once it has asked for a message.
    server: Option<ProcId>,
    queue: VecDeque<Message>,
}

struct Waiting {
    caller: usize,
    call: u64,
    thread: ProcId,
    point: u8,
    answer: Option<Answer>,
}

struct Talk {
    points: Vec<Point>,
    waiting: Vec<Waiting>,
    calls: u64,
}

static TALK: Lock<Talk> = Lock::new(Talk {
    points: Vec::new(),
    waiting: Vec::new(),
    calls: 0,
});

/// A new talking point, for the kernel to hand out tickets for.
pub fn new_point() -> Option<u8> {
    TALK.with(|t| {
        if t.points.len() >= MAX_POINTS || t.points.try_reserve(1).is_err() {
            return None;
        }
        t.points.push(Point {
            open: true,
            server: None,
            queue: VecDeque::new(),
        });
        u8::try_from(t.points.len() - 1).ok()
    })
}

/// Queues a message for a point; its `call` is filled in here. The caller
/// then waits for `answer_for`.
pub fn send(point: u8, caller: usize, thread: ProcId, mut message: Message) -> Result<(), Refusal> {
    let server = TALK.with(|t| {
        let Some(p) = t.points.get_mut(usize::from(point)) else {
            return Err(Refusal::NoServer);
        };
        if !p.open {
            return Err(Refusal::NoServer);
        }
        if p.queue.try_reserve(1).is_err() || t.waiting.try_reserve(1).is_err() {
            return Err(Refusal::NoMemory);
        }
        t.calls = t.calls.wrapping_add(1);
        message.call = t.calls;
        p.queue.push_back(message);
        let server = p.server;
        t.waiting.push(Waiting {
            caller,
            call: t.calls,
            thread,
            point,
            answer: None,
        });
        Ok(server)
    })?;
    // Outside the lock: waking may switch threads.
    if let Some(server) = server {
        threads::wake(server);
    }
    Ok(())
}

/// The answer to `caller`'s message, once there is one.
pub fn answer_for(caller: usize) -> Option<Answer> {
    TALK.with(|t| {
        let at = t
            .waiting
            .iter()
            .position(|w| w.caller == caller && w.answer.is_some())?;
        t.waiting.swap_remove(at).answer
    })
}

/// The next message for a point, taken by the thread serving it.
pub fn take(point: u8, server: ProcId) -> Option<Message> {
    TALK.with(|t| {
        let p = t.points.get_mut(usize::from(point))?;
        p.server = Some(server);
        p.queue.pop_front()
    })
}

/// Gives `caller` its answer to `call`, if it is still waiting for it.
pub fn answer(caller: usize, call: u64, answer: Answer) {
    let thread = TALK.with(|t| {
        let w = t
            .waiting
            .iter_mut()
            .find(|w| w.caller == caller && w.call == call && w.answer.is_none())?;
        w.answer = Some(answer);
        Some(w.thread)
    });
    if let Some(thread) = thread {
        threads::wake(thread);
    }
}

/// The program serving a point has ended: everyone waiting on it is told,
/// instead of waiting forever (D86).
pub fn close(point: u8) {
    TALK.with(|t| {
        if let Some(p) = t.points.get_mut(usize::from(point)) {
            p.open = false;
            p.server = None;
            // Gives its room back too: a closed point never queues again.
            p.queue = VecDeque::new();
        }
    });
    // One at a time, so that waking needs no memory and nobody is missed:
    // a caller is never woken by anything else.
    while let Some(thread) = TALK.with(|t| {
        let w = t
            .waiting
            .iter_mut()
            .find(|w| w.point == point && w.answer.is_none())?;
        w.answer = Some(Err(Refusal::NoServer));
        Some(w.thread)
    }) {
        threads::wake(thread);
    }
}

/// How many messages wait at a point, for the tests.
#[cfg(feature = "test-programs")]
pub fn queued(point: u8) -> usize {
    TALK.with(|t| {
        t.points
            .get(usize::from(point))
            .map_or(0, |p| p.queue.len())
    })
}

/// A caller has ended: its message and its answer are dropped.
pub fn forget(caller: usize) {
    TALK.with(|t| {
        t.waiting.retain(|w| w.caller != caller);
        for p in t.points.iter_mut() {
            p.queue.retain(|m| m.caller != caller);
        }
    });
}
