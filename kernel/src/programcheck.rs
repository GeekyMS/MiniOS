//! Runs the hostile programs and checks the kernel from the inside, then
//! leaves QEMU (test builds only). Each program prints how it ended; the
//! test on the Mac checks those lines.
use alloc::vec::Vec;

use minios_core::process::ProcId;

use crate::arch::memory::{self, allocate_program_frame, free_program_frame, with_program_frame};
use crate::arch::programs as images;
use crate::arch::qemu;
use crate::arch::timer::now_us;
use crate::console::println;
use crate::programs::{self, Started};
use crate::threads;

const LIMIT: usize = 256 << 10;

pub fn start() {
    if let Err(why) = threads::spawn("check", 0, run, 0) {
        panic!("cannot start the checks: {why:?}");
    }
}

fn run(_: usize) {
    let mut failed = 0;
    let mut check = |name: &str, ok: bool| {
        println!("{} {name}", if ok { "ok  " } else { "FAIL" });
        failed += u64::from(!ok);
    };
    // First of all, so that it gets the memory that held junk before boot.
    let snoop = programs::start("snoop", images::snoop(), LIMIT * 2);
    check("the first program starts", snoop.is_ok());
    if let Ok(snoop) = snoop {
        wait_for(&[snoop.id]);
    }
    // Runs all along, never giving the processor up by itself.
    let spinner = programs::start("spin", images::spin(), LIMIT);
    check("a program that never stops starts", spinner.is_ok());

    // WHY: the kernel's lists keep their room after a busy moment. More
    // programs at once than any attack round has makes them as big as they
    // will get, so that after this any growth is a leak.
    let naps: Vec<ProcId> = (0..64)
        .filter_map(|_| programs::start("nap", images::nap(), LIMIT).ok())
        .map(|s| s.id)
        .collect();
    check("64 programs can run at once", naps.len() == 64);
    wait_for(&naps);

    let (slowest, _) = attack();
    println!("longest wait for the processor: {} ms", slowest / 1000);
    check(
        "the kernel keeps running while programs attack",
        slowest < 1_000_000,
    );
    let before = usage();
    let (_, all) = attack();
    check("every hostile program started", all);
    let after = usage();
    if after != before {
        println!("memory before {before:?}, after {after:?}");
    }
    check("no memory is lost when programs end", after == before);
    check("programs land at different addresses", random_places());
    check("program memory is wiped when freed", wiped_when_freed());
    qemu::exit(failed)
}

/// Starts every hostile program and waits for them to end. Returns the
/// longest the kernel had to wait for the processor meanwhile, and whether
/// all of them started.
fn attack() -> (u64, bool) {
    let mut ids = Vec::new();
    let mut all = true;
    let mut add = |name, code, limit| match programs::start(name, code, limit) {
        Ok(Started { id, .. }) => ids.push(id),
        Err(why) => {
            println!("cannot start {name}: {why:?}");
            all = false;
        }
    };
    for (name, code) in [
        ("read_kernel", images::read_kernel()),
        ("write_kernel", images::write_kernel()),
        ("run_kernel", images::run_kernel()),
        ("read_nothing", images::read_nothing()),
        ("write_code", images::write_code()),
        ("run_data", images::run_data()),
        ("run_stack", images::run_stack()),
        ("overflow_stack", images::overflow_stack()),
        ("mask_interrupts", images::mask_interrupts()),
        ("read_system_register", images::read_system_register()),
        ("change_page_tables", images::change_page_tables()),
        ("call_el2", images::call_el2()),
        ("call_el3", images::call_el3()),
        ("return_to_kernel", images::return_to_kernel()),
        ("wait_for_interrupt", images::wait_for_interrupt()),
        ("flush_caches", images::flush_caches()),
        ("zero_cache_line", images::zero_cache_line()),
        ("read_clock", images::read_clock()),
        ("read_cycle_counter", images::read_cycle_counter()),
        ("use_floating_point", images::use_floating_point()),
        ("breakpoint", images::breakpoint()),
        ("misaligned_jump", images::misaligned_jump()),
        ("bad_requests", images::bad_requests()),
        ("registers", images::registers()),
        ("registers_too", images::registers()),
        ("greedy", images::greedy()),
        ("spoof", images::spoof()),
        ("fuzz", images::fuzz()),
    ] {
        add(name, code, LIMIT);
    }
    (wait_for(&ids), all)
}

fn wait_for(ids: &[ProcId]) -> u64 {
    let mut slowest = 0;
    while ids.iter().any(|&id| threads::cpu_ms(id).is_some()) {
        let start = now_us();
        threads::sleep_ms(10);
        slowest = slowest.max(now_us() - start);
    }
    slowest
}

fn usage() -> (usize, usize, usize) {
    (
        memory::heap_used_bytes(),
        // A thread slot keeps its stack, so a slot used for the first time
        // takes memory for good. That is not a leak.
        memory::free_bytes() + memory::stack_bytes(),
        memory::program_free_bytes(),
    )
}

fn random_places() -> bool {
    let mut seen: Vec<Started> = Vec::new();
    for _ in 0..8 {
        match programs::start("quiet", images::quiet(), LIMIT) {
            Ok(started) => seen.push(started),
            Err(_) => return false,
        }
    }
    let ids: Vec<ProcId> = seen.iter().map(|s| s.id).collect();
    wait_for(&ids);
    seen.iter().enumerate().all(|(i, a)| {
        seen[..i]
            .iter()
            .all(|b| a.code != b.code && a.stack_top != b.stack_top && a.extra != b.extra)
    })
}

fn wiped_when_freed() -> bool {
    let Some(mut frame) = allocate_program_frame() else {
        return false;
    };
    with_program_frame(&mut frame, |bytes| bytes.fill(0xaa));
    let address = frame.address();
    free_program_frame(frame);
    memory::program_frame_is_zero(address)
}
