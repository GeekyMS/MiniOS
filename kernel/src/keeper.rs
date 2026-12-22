//! Keeps the shell running (D99): when it ends, a fresh copy starts with
//! fresh tickets, at most `RESTARTS` times a minute. After that the kernel
//! gives up and says so, so that a shell that crashes at once cannot keep
//! the machine busy for ever.
use alloc::vec::Vec;

use crate::arch::timer::uptime_ms;
use crate::console::println;
use crate::programs;
use crate::threads;
use crate::tickets::Ticket;

/// The most restarts within `WINDOW_MS`.
const RESTARTS: usize = 3;
const WINDOW_MS: u64 = 60_000;

/// Runs `name` until it has ended too often. Returns how many times it
/// started.
pub fn keep(name: &str, limit: usize, tickets: &dyn Fn() -> Vec<Ticket>, text: &[u8]) -> u32 {
    let mut restarted: [Option<u64>; RESTARTS] = [None; RESTARTS];
    let mut starts = 0;
    loop {
        match programs::start_with(name, limit, &tickets(), text) {
            Ok(started) => {
                starts += 1;
                while threads::cpu_ms(started.id).is_some() {
                    threads::sleep_ms(20);
                }
            }
            // Counts as an ending: a start that keeps failing is given up
            // on too.
            Err(why) => println!("cannot start {name}: {why:?}"),
        }
        let now = uptime_ms();
        for at in restarted.iter_mut() {
            if at.is_some_and(|t| now.saturating_sub(t) >= WINDOW_MS) {
                *at = None;
            }
        }
        match restarted.iter_mut().find(|at| at.is_none()) {
            Some(free) => {
                *free = Some(now);
                println!("starting a fresh {name}");
            }
            None => {
                println!("{name} ended {RESTARTS} times within a minute: not starting it again");
                return starts;
            }
        }
    }
}
