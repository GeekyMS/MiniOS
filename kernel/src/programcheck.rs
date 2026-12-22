//! Runs the hostile programs and checks the kernel from the inside, then
//! leaves QEMU (test builds only). Each program prints how it ended; the
//! test on the Mac checks those lines.
use alloc::vec::Vec;

use minios_core::process::ProcId;

use crate::arch::memory::{self, allocate_program_frame, free_program_frame, with_program_frame};
use crate::arch::qemu;
use crate::arch::timer::now_us;
use crate::console::println;
use crate::elf::ElfError;
use crate::programs::{self, StartError, Started};
use crate::tickets::Ticket;
use crate::{disk, keeper, talk, threads};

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
    let snoop = programs::start("snoop", LIMIT * 2, &[]);
    check("the first program starts", snoop.is_ok());
    if let Ok(snoop) = snoop {
        wait_for(&[snoop.id]);
    }
    // Runs all along, never giving the processor up by itself.
    let spinner = programs::start("spin", LIMIT, &[]);
    check("a program that never stops starts", spinner.is_ok());

    // WHY: the kernel's lists keep their room after a busy moment. More
    // programs at once than any attack round has makes them as big as they
    // will get, so that after this any growth is a leak.
    let naps: Vec<ProcId> = (0..64)
        .filter_map(|_| programs::start("nap", LIMIT, &[]).ok())
        .map(|s| s.id)
        .collect();
    check("64 programs can run at once", naps.len() == 64);
    wait_for(&naps);

    let refused = programs::start("writable_code", LIMIT, &[]);
    check(
        "a program file with writable code is refused",
        matches!(refused, Err(StartError::BadProgram(ElfError::WritableCode))),
    );
    // Serves every round, so its memory is in use before the first.
    let disk = programs::start_file_system(LIMIT, disk::MEMORY);
    // The files demo (D100): the librarian holds the whole disk and gives
    // `reader` one folder. The test checks their lines.
    let reader = Ticket::Start(programs::built_in("reader").unwrap_or(u8::MAX));
    match programs::start("librarian", LIMIT, &[Ticket::Print, disk, reader]) {
        Ok(librarian) => {
            wait_for(&[librarian.id]);
        }
        Err(why) => println!("cannot start librarian: {why:?}"),
    }
    // The test boots with the demo card (D90).
    let card = disk::start_card();
    check(
        "the SD card's data section is found",
        matches!(card, Ok(s) if s.first == 4096 && s.count == 2048),
    );
    check(
        "the card is looked for only once",
        disk::start_card().is_err(),
    );

    let (slowest, _) = attack(disk);
    println!("longest wait for the processor: {} ms", slowest / 1000);
    check(
        "the kernel keeps running while programs attack",
        slowest < 1_000_000,
    );
    let before = usage();
    let (_, all) = attack(disk);
    check("every hostile program started", all);
    let after = usage();
    if after != before {
        println!("memory before {before:?}, after {after:?}");
    }
    check("no memory is lost when programs end", after == before);
    // The shell's keeper (D99), with a program that crashes at once: three
    // restarts, then it gives up instead of looping for ever.
    let starts = keeper::keep("read_kernel", LIMIT, &Vec::new, &[]);
    check(
        "a program that keeps crashing is restarted 3 times, then given up on",
        starts == 4,
    );
    check("programs land at different addresses", random_places());
    check("program memory is wiped when freed", wiped_when_freed());
    qemu::exit(failed)
}

/// Starts every hostile program and waits for them to end. Returns the
/// longest the kernel had to wait for the processor meanwhile, and whether
/// all of them started.
fn attack(disk: Ticket) -> (u64, bool) {
    let mut ids = Vec::new();
    let mut all = true;
    let start = |name: &str| Ticket::Start(programs::built_in(name).unwrap_or(u8::MAX));
    // WHY: kept on the heap. As arrays on the stack, in a debug build, the
    // lists filled most of this thread's 32 KB stack (EXPERIMENTS, B6a).
    let mut list: Vec<(&str, usize, Vec<Ticket>)> = Vec::new();
    for name in [
        "read_kernel",
        "write_kernel",
        "run_kernel",
        "read_nothing",
        "write_code",
        "run_data",
        "run_stack",
        "overflow_stack",
        "mask_interrupts",
        "read_system_register",
        "change_page_tables",
        "call_el2",
        "call_el3",
        "return_to_kernel",
        "wait_for_interrupt",
        "flush_caches",
        "zero_cache_line",
        "read_clock",
        "read_cycle_counter",
        "use_floating_point",
        "breakpoint",
        "misaligned_jump",
        "registers",
        "registers",
        "greedy",
        "fuzz",
        "no_tickets",
    ] {
        list.push((name, LIMIT, Vec::new()));
    }
    list.push(("bad_requests", LIMIT, [Ticket::Print].to_vec()));
    list.push(("spoof", LIMIT, [Ticket::Print].to_vec()));
    list.push((
        "parent",
        LIMIT,
        [Ticket::Print, start("child_no_print"), start("child_print")].to_vec(),
    ));
    list.push(("orphan_maker", LIMIT, [start("spin")].to_vec()));
    list.push(("bomb", 4 * LIMIT, [start("bomb")].to_vec()));
    list.push(("recycler", LIMIT, [start("quiet")].to_vec()));
    list.push(("fs_attacks", LIMIT, [disk].to_vec()));
    // Two at once, so they share the card.
    for _ in 0..2 {
        let tickets = [Ticket::Disk(disk::CARD), Ticket::Disk(disk::MEMORY)];
        list.push(("block_attacks", LIMIT, tickets.to_vec()));
    }
    // A server that misbehaves and crashes, and its one caller.
    let point = talk::new_point().unwrap_or(u8::MAX);
    list.push(("bad_server", LIMIT, [Ticket::Serve(point)].to_vec()));
    list.push((
        "stranded",
        LIMIT,
        [Ticket::Talk { point, badge: 5 }].to_vec(),
    ));
    for (name, limit, tickets) in list {
        match programs::start(name, limit, &tickets) {
            Ok(Started { id, .. }) => ids.push(id),
            Err(why) => {
                println!("cannot start {name}: {why:?}");
                all = false;
            }
        }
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
        match programs::start("quiet", LIMIT, &[]) {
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
