// The process MiniOS schedules. It stops itself immediately (so the
// scheduler, not the OS, decides when it first runs), then burns CPU until
// it has used the requested amount of *CPU time* and exits with code 0.
//
// WHY: the burst is measured in this process's own CPU time, not wall time,
// so time spent stopped or waiting for a turn does not count towards it.
use std::hint::black_box;
use std::process::exit;

use nix::sys::signal::{Signal, raise};
use nix::time::{ClockId, clock_gettime};

fn cpu_ms() -> u64 {
    let ts = clock_gettime(ClockId::CLOCK_PROCESS_CPUTIME_ID).expect("clock_gettime");
    ts.tv_sec() as u64 * 1_000 + ts.tv_nsec() as u64 / 1_000_000
}

fn main() {
    let burst_ms: u64 = match std::env::args().nth(1).and_then(|a| a.parse().ok()) {
        Some(ms) => ms,
        None => {
            eprintln!("usage: worker <cpu_ms>");
            exit(2);
        }
    };

    raise(Signal::SIGSTOP).expect("raise SIGSTOP");

    let start = cpu_ms();
    let mut x: u64 = 1;
    while cpu_ms() - start < burst_ms {
        for _ in 0..10_000 {
            x = black_box(
                x.wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407),
            );
        }
    }
    black_box(x);
}
