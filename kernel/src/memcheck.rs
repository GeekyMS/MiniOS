//! Checks the kernel's memory from the inside, then leaves QEMU (test builds
//! only). The test fills memory with 0xAA before the kernel starts.
use alloc::boxed::Box;
use alloc::format;
use alloc::vec::Vec;

use minios_core::cfs::CfsScheduler;
use minios_core::manager::{Manager, ManagerError};
use minios_core::process::Backend;
use minios_core::process_table::{DEFAULT_MAX_PROCESSES, MAX_NAME_BYTES, TableError};

use crate::arch::memory::{self, allocate_frame, contents, free_frame};
use crate::arch::qemu;
use crate::arch::sabotage::{count_in_heap, peek};
use crate::console::println;
use crate::frames::FRAME_SIZE;

const JUNK: u8 = 0xaa;

type Check = (&'static str, fn() -> bool);

pub fn run() -> ! {
    let checks: [Check; 7] = [
        (
            "junk from before boot is gone from the heap",
            heap_starts_clean,
        ),
        (
            "junk from before boot is never handed out",
            frames_start_clean,
        ),
        ("a freed frame is wiped", freed_frame_is_wiped),
        ("freed heap memory is wiped", freed_heap_is_wiped),
        (
            "an impossible request is refused, and work goes on",
            refusal,
        ),
        ("the scheduler core runs in the kernel", scheduler),
        ("the most processes allowed fit in memory", full_table),
    ];
    let mut failed = 0;
    for (name, check) in checks {
        let before = (memory::heap_used_bytes(), memory::free_bytes());
        let ok = check();
        let leaked = before != (memory::heap_used_bytes(), memory::free_bytes());
        println!(
            "{}{} {name}",
            if ok { "ok  " } else { "FAIL" },
            if leaked { " LEAK" } else { "" }
        );
        failed += u64::from(!ok || leaked);
    }
    qemu::exit(failed)
}

fn heap_starts_clean() -> bool {
    count_in_heap([JUNK; 8]) == 0
}

/// Where the test put junk in memory before boot. On a PC the firmware
/// uses the memory below for itself, leaving its own leftovers.
#[cfg(target_arch = "aarch64")]
const JUNK_FROM: usize = 4 << 20;
#[cfg(target_arch = "x86_64")]
const JUNK_FROM: usize = 16 << 20;

fn frames_start_clean() -> bool {
    // Every frame handed out on the way to the junk must be clean too.
    let mut held = Vec::new();
    let mut clean = true;
    let mut junk_was_there = false;
    while let Some(mut frame) = allocate_frame() {
        clean &= contents(&mut frame).iter().all(|&b| b == 0);
        let address = frame.address();
        held.push(frame);
        if address >= JUNK_FROM {
            // The neighbour has not been handed out, so what was there
            // before boot still is: the test's junk, or on a PC the
            // firmware's leftovers. Without it this check would prove
            // nothing.
            junk_was_there = (0..FRAME_SIZE).any(|i| peek(address + FRAME_SIZE + i) != 0);
            break;
        }
    }
    for frame in held {
        free_frame(frame);
    }
    clean && junk_was_there
}

fn freed_frame_is_wiped() -> bool {
    let Some(mut frame) = allocate_frame() else {
        return false;
    };
    let address = frame.address();
    contents(&mut frame).fill(0x5e);
    let written = (0..FRAME_SIZE).all(|i| peek(address + i) == 0x5e);
    free_frame(frame);
    written && (0..FRAME_SIZE).all(|i| peek(address + i) == 0)
}

fn freed_heap_is_wiped() -> bool {
    // Built at run time, so the only copies are the ones made here.
    let secret: [u8; 8] = core::array::from_fn(|i| core::hint::black_box(i as u8 * 7 + 0x91));
    let mut held: Vec<u8> = Vec::new();
    for _ in 0..100 {
        held.extend(secret); // grows, so it also moves and leaves copies
    }
    let written = count_in_heap(secret) == 100;
    drop(held);
    written && count_in_heap(secret) == 0
}

fn refusal() -> bool {
    let mut big: Vec<u8> = Vec::new();
    let refused = big.try_reserve_exact(2 << 20).is_err();
    refused && big.try_reserve_exact(1000).is_ok()
}

fn simulated(burst_ms: u64) -> Backend {
    Backend::Simulated {
        burst_ms,
        remaining_ms: burst_ms,
    }
}

fn scheduler() -> bool {
    let mut m = Manager::with_scheduler(Box::new(CfsScheduler::default()));
    for (name, burst) in [("A", 30), ("B", 10), ("C", 20)] {
        if m.add(name, 0, simulated(burst), 0).is_err() {
            return false;
        }
    }
    let mut now = 0;
    while !m.is_idle() && now < 1000 {
        m.dispatch_next(now);
        now += 1;
        if m.tick(now, 1).is_err() || m.check_invariants().is_err() {
            return false;
        }
    }
    now == 60 && m.metrics().procs.len() == 3
}

fn full_table() -> bool {
    let mut m = Manager::with_scheduler(Box::new(CfsScheduler::default()));
    for n in 0..DEFAULT_MAX_PROCESSES {
        let name = format!("{n:0width$}", width = MAX_NAME_BYTES);
        if m.add(name, 0, simulated(1), 0).is_err() {
            return false;
        }
    }
    println!("     heap used: {} bytes", memory::heap_used_bytes());
    m.add("one more", 0, simulated(1), 0) == Err(ManagerError::Table(TableError::TooManyProcesses))
}
