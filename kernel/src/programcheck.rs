//! Runs the hostile programs and checks the kernel from the inside, then
//! leaves QEMU (test builds only). Each program prints how it ended; the
//! test on the Mac checks those lines.
use alloc::vec::Vec;

use minios_core::manager::ManagerError;
use minios_core::process::ProcId;
use minios_core::process_table::TableError;

use crate::arch::memory::{self, allocate_program_frame, free_program_frame, with_program_frame};
use crate::arch::qemu;
use crate::arch::timer::now_us;
use crate::board::rng;
use crate::console::println;
use crate::elf::ElfError;
use crate::programs::{self, Outcome, StartError, Started};
use crate::space::SpaceError;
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
    // Bigger still, for the same reason.
    check(
        "every limit reached at once leaves the kernel heap room to spare",
        full_house(),
    );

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
    // The test boots the Pi with the demo card (D90), and the PC with its
    // disk behind an IOMMU (D126, D131).
    let card = disk::start_card();
    #[cfg(target_arch = "aarch64")]
    check(
        "the SD card's data section is found",
        matches!(card, Ok(s) if s.first == 4096 && s.count == 2048),
    );
    #[cfg(target_arch = "x86_64")]
    {
        check(
            "the PC disk's MiniOS partition is found, through the IOMMU",
            matches!(card, Ok(s) if s.first == 71680 && s.count == 2048),
        );
        dma_attacks(&mut check);
    }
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

    // B8 (D101 to D107).
    check(
        "a caller stops waiting when its time is up, and a late answer is thrown away",
        late_answers(),
    );
    let (chatty_ms, others_ms) = printing();
    println!("16 KB of printing took {chatty_ms} ms; a short program meanwhile {others_ms} ms");
    check(
        "a program that prints too much is slowed down, and others still print",
        chatty_ms >= 1500 && others_ms < 500,
    );
    check(
        "a program waiting for ever ends at once when its starter ends",
        deserted(),
    );
    check(
        "a program cannot read or change another program's memory",
        other_programs_memory(),
    );
    check(
        "random chains of requests are answered as the rules say",
        chains(disk),
    );
    #[cfg(target_arch = "x86_64")]
    check(
        "a program's tables hold nothing of the kernel but the door",
        door(),
    );
    // WHY: last, after every program above has entered the kernel many
    // times, in every way.
    #[cfg(target_arch = "x86_64")]
    check(
        "nothing of a program is left on the door stack",
        crate::arch::door_stack_is_clean(),
    );
    let deepest = threads::deepest_stack();
    println!("deepest kernel stack: {deepest} bytes of 32768");
    check(
        "no kernel stack has used more than half its room",
        deepest > 0 && deepest <= 16 << 10,
    );
    qemu::exit(failed)
}

/// The exit code of a program `start_watched` started, if it exits within
/// 30 s. A defense that fails may leave it waiting for ever: the check then
/// fails instead of hanging.
fn exited(started: &Result<Started, StartError>) -> Option<u64> {
    ended(started).and_then(|o| match o {
        Outcome::Exited(code) => Some(code),
        _ => None,
    })
}

fn ended(started: &Result<Started, StartError>) -> Option<Outcome> {
    programs::ended_within(started.as_ref().ok()?, 30_000)
}

/// As many programs as the kernel allows, each with the biggest message
/// waiting at a point nobody serves (D125). The kernel must refuse more
/// for one of its own limits, not for want of heap, and its heap must
/// keep a quarter free. Closing the point ends them all.
/// The IOMMU against a disk aimed elsewhere and a hostile device (D131).
#[cfg(target_arch = "x86_64")]
fn dma_attacks(check: &mut dyn FnMut(&str, bool)) {
    use crate::board::{dma_attack, storage};
    check(
        "reading the disk through the IOMMU caused no fault",
        storage::faults().is_empty(),
    );
    let mut first = [0; disk::BLOCK];
    let read = disk::read(disk::CARD, 0, &mut first).is_ok();
    let Some(mut secret) = crate::arch::memory::allocate_frame() else {
        check("a frame for the disk test", false);
        return;
    };
    crate::arch::memory::contents(&mut secret).fill(0x5a);
    let target = secret.address();
    let _ = disk::aim_disk_at(target);
    let kept = crate::arch::memory::contents(&mut secret)
        .iter()
        .all(|&b| b == 0x5a);
    let faults = storage::faults();
    let blocked = faults.iter().any(|f| f.address == target as u64);
    crate::arch::memory::free_frame(secret);
    let mut again = [0; disk::BLOCK];
    let still = disk::read(disk::CARD, 0, &mut again).is_ok() && again == first;
    println!("disk aimed at kernel memory: faults {faults:?}");
    check(
        "the disk, aimed at kernel memory, is blocked and the memory unchanged",
        read && kept && blocked,
    );
    check("the disk still reads after being blocked", still);
    let Some(attack) = dma_attack::run() else {
        check("the hostile test device is there", false);
        return;
    };
    check(
        "every device but the disk had its memory copying off",
        attack.was_stopped && attack.earlier_faults.is_empty(),
    );
    check(
        "a hostile device writing kernel memory is blocked, the memory unchanged",
        attack.write_blocked && attack.secret_kept,
    );
    check(
        "a hostile device reading kernel memory is blocked",
        attack.read_blocked,
    );
    println!("fake interrupt: faults {:?}", attack.interrupt_faults);
    check(
        "a hostile device posing as the keyboard's interrupt is blocked",
        attack.posing_blocked,
    );
    check(
        "a hostile device faking any other interrupt is blocked",
        attack.interrupt_blocked,
    );
}

fn full_house() -> bool {
    let Some(point) = talk::new_point() else {
        return false;
    };
    let talk = [Ticket::Talk { point, badge: 0 }];
    let mut ids = Vec::new();
    let refused = loop {
        match programs::start("hoarder", LIMIT, &talk) {
            Ok(s) => ids.push(s.id),
            Err(why) => break why,
        }
    };
    let begin = now_us();
    while talk::queued(point) < ids.len() && now_us() - begin < 10_000_000 {
        threads::sleep_ms(10);
    }
    let queued = talk::queued(point);
    let peak = memory::heap_used_bytes();
    println!(
        "{} programs at once, {queued} messages waiting, then refused: {refused:?}; \
         kernel heap {peak} bytes of {}",
        ids.len(),
        memory::HEAP_SIZE
    );
    talk::close(point);
    wait_for(&ids);
    let at_a_limit = matches!(
        refused,
        StartError::Memory(SpaceError::TooManyPrograms)
            | StartError::Thread(ManagerError::Table(TableError::TooManyProcesses))
    );
    at_a_limit && queued == ids.len() && peak <= memory::HEAP_SIZE / 4 * 3
}

/// `patient` gives up on `late_server` after 200 ms (D106), then calls
/// again and must get the second answer, not the late first one.
fn late_answers() -> bool {
    let Some(point) = talk::new_point() else {
        return false;
    };
    let server = programs::start_watched("late_server", LIMIT, &[Ticket::Serve(point)], &[]);
    let begin = now_us();
    let caller =
        programs::start_watched("patient", LIMIT, &[Ticket::Talk { point, badge: 0 }], &[]);
    let caller = exited(&caller);
    let waited = now_us() - begin;
    // If the caller failed, the server may wait for ever for its second call.
    let server = match caller {
        Some(0) => exited(&server),
        _ => None,
    };
    if caller != Some(0) || server != Some(0) {
        println!("patient {caller:?}, late_server {server:?}");
    }
    caller == Some(0) && server == Some(0) && waited >= 200_000
}

/// How long `chatty` took to print 16 KB (D107), and how long a short
/// program that started meanwhile took. Both in ms.
fn printing() -> (u64, u64) {
    let begin = now_us();
    let chatty = programs::start_watched("chatty", LIMIT, &[Ticket::Print], &[]);
    threads::sleep_ms(100);
    let other_begin = now_us();
    let other = programs::start_watched("hello", LIMIT, &[Ticket::Print], &[]);
    let other_ok = exited(&other) == Some(0);
    let other_ms = (now_us() - other_begin) / 1000;
    let chatty_ok = exited(&chatty) == Some(0);
    let chatty_ms = (now_us() - begin) / 1000;
    if !chatty_ok || !other_ok {
        return (0, u64::MAX);
    }
    (chatty_ms, other_ms)
}

/// `deserter` starts `sleeper`, which sleeps for ever, and ends. The
/// sleeper must be woken to end with it (D76, D101), well within a second.
fn deserted() -> bool {
    let sleeper = Ticket::Start(programs::built_in("sleeper").unwrap_or(u8::MAX));
    let deserter = programs::start_watched("deserter", LIMIT, &[sleeper], &[]);
    if exited(&deserter) != Some(0) {
        return false;
    }
    let begin = now_us();
    while programs::is_running("sleeper") {
        if now_us() - begin > 1_000_000 {
            return false;
        }
        threads::sleep_ms(10);
    }
    true
}

/// `secret` keeps a value at the start of its extra memory. `peek` aims at
/// that address, and at `secret`'s stack, from its own memory (C1): there
/// is nothing there for it, so it must be ended, and the secret unchanged.
fn other_programs_memory() -> bool {
    let secret = programs::start_watched("secret", LIMIT, &[], &[]);
    let Ok(place) = secret.as_ref().map(|s| (s.extra, s.stack_top)) else {
        return false;
    };
    // Time for it to put the secret in place.
    threads::sleep_ms(200);
    let (extra, stack_top) = place;
    let mut ended = true;
    for (how, address) in [(b'r', extra), (b'w', extra), (b'r', stack_top - 16)] {
        let mut text = Vec::new();
        text.push(how);
        text.push(b' ');
        text.extend_from_slice(alloc::format!("{address:x}").as_bytes());
        let peek = programs::start_watched("peek", LIMIT, &[Ticket::Print], &text);
        ended &= self::ended(&peek) == Some(Outcome::Failed);
    }
    let secret = exited(&secret);
    if secret != Some(0) {
        println!("secret {secret:?}");
    }
    ended && secret == Some(0)
}

/// The door (D121): its tables are as they should be, and `peek`, aimed at
/// the door and at kernel memory beyond it, is ended for both. Each ending
/// says which it found: present for the kernel only, or not there.
#[cfg(target_arch = "x86_64")]
fn door() -> bool {
    if let Err(why) = crate::arch::audit_door() {
        println!("door: {why}");
        return false;
    }
    crate::arch::door_and_beyond().iter().all(|address| {
        let text = alloc::format!("r {address:x}");
        let peek = programs::start_watched("peek", LIMIT, &[], text.as_bytes());
        ended(&peek) == Some(Outcome::Failed)
    })
}

/// `chains` (D102), with a random seed, printed so that a failing run can
/// be repeated.
fn chains(disk: Ticket) -> bool {
    let seed = rng::random().unwrap_or(1) % 1_000_000_007;
    println!("chains seed: {seed}");
    let quiet = Ticket::Start(programs::built_in("quiet").unwrap_or(u8::MAX));
    let tickets = [Ticket::Print, disk, quiet, Ticket::Disk(disk::MEMORY)];
    let text = alloc::format!("{seed}");
    let run = programs::start_watched("chains", LIMIT, &tickets, text.as_bytes());
    exited(&run) == Some(0)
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
        "use_floating_point",
        "breakpoint",
        "registers",
        "registers",
        "greedy",
        "fuzz",
        "no_tickets",
    ] {
        list.push((name, LIMIT, Vec::new()));
    }
    // Those only this processor has.
    for &(name, _) in crate::arch::programs::HOSTILE {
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
    #[cfg(target_arch = "aarch64")]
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
