//! What the kernel shows when it starts: a program that starts two more,
//! the file system with a program reading through it, a few threads
//! competing for the processor, and an echo of whatever is typed.
use minios_core::process::ProcId;

use crate::arch::timer::uptime_ms;
use crate::console::println;
use crate::interrupts::INPUT;
use crate::tickets::Ticket;
use crate::{board, disk, programs, threads};

const SECONDS: u64 = 5;

/// What the demo program may use (D69).
const PROGRAM_LIMIT: usize = 256 << 10;

pub fn start() {
    // It starts the other two itself, giving each only what it should have.
    let tickets = |name| programs::built_in(name).map(Ticket::Start);
    let (Some(hello), Some(intruder)) = (tickets("hello"), tickets("intruder")) else {
        panic!("the demo programs are missing");
    };
    let started = programs::start("launcher", PROGRAM_LIMIT, &[Ticket::Print, hello, intruder]);
    if let Err(why) = started {
        panic!("cannot start the launcher: {why:?}");
    }
    // The librarian gets the whole disk, and hands `reader` one folder.
    let Some(reader) = tickets("reader") else {
        panic!("the reader program is missing");
    };
    librarian(disk::MEMORY, reader);
    // Then the same on the SD card's data section, with its own copy of the
    // file system (D89, D90). Without a usable card the rest goes on.
    match disk::start_card() {
        Ok(section) => {
            println!(
                "SD card: reading its data section ({} blocks from block {})",
                section.count, section.first
            );
            librarian(disk::CARD, reader);
        }
        Err(why) => println!("SD card: not used: {why}"),
    }
    // A program that has run and is now waiting in a request: the kernel
    // must not see its memory, even right after serving it.
    #[cfg(feature = "test-peek-program")]
    {
        let Ok(napping) = programs::start("nap", PROGRAM_LIMIT, &[]) else {
            panic!("cannot start nap");
        };
        threads::sleep_ms(50);
        crate::arch::sabotage::read_at(napping.code);
        println!("SURVIVED");
    }
    // The first program memory, which the kernel must not see directly.
    #[cfg(feature = "test-peek-pool")]
    {
        crate::arch::sabotage::peek(crate::arch::memory::PROGRAM_MEMORY);
        println!("SURVIVED");
    }
    println!("ready, type something");
    for (name, entry) in [
        ("echo", echo as threads::Entry),
        ("clock", clock),
        #[cfg(feature = "test-thread-panic")]
        ("broken", |_| panic!("deliberate thread crash")),
        #[cfg(feature = "test-thread-overflow")]
        ("broken", |_| {
            let here = 0_u8;
            println!("stack {:#018x}", (&raw const here).addr());
            crate::sabotage::recurse(0);
        }),
    ] {
        if let Err(why) = threads::spawn(name, 0, entry, 0) {
            panic!("cannot start {name}: {why:?}");
        }
    }
}

/// Starts the file system on `which` disk and the librarian with it, and
/// waits for the librarian, so that the two disks' lines do not mix.
fn librarian(which: u8, reader: Ticket) {
    let fs = programs::start_file_system(PROGRAM_LIMIT, which);
    let tickets = [Ticket::Print, fs, reader];
    match programs::start("librarian", PROGRAM_LIMIT, &tickets) {
        Ok(started) => {
            while threads::cpu_ms(started.id).is_some() {
                threads::sleep_ms(10);
            }
        }
        Err(why) => panic!("cannot start the librarian: {why:?}"),
    }
}

/// Never gives up the processor by itself.
fn busy(_: usize) {
    while uptime_ms() < SECONDS * 1000 {
        core::hint::spin_loop();
    }
}

fn clock(_: usize) {
    let workers = [("heavy", -5), ("normal", 0), ("light", 5)]
        .map(|(name, nice)| (name, nice, threads::spawn(name, nice, busy, 0)));
    for second in 1..=SECONDS {
        if second == SECONDS {
            // Just before they finish, as their records end with them.
            sleep_until(SECONDS * 1000 - 100);
            show(&workers);
        }
        sleep_until(second * 1000);
        println!("up {second} s");
    }
}

fn sleep_until(ms: u64) {
    while uptime_ms() < ms {
        threads::sleep_ms(10);
    }
}

fn show(workers: &[(&str, i8, Result<ProcId, minios_core::manager::ManagerError>)]) {
    for (name, nice, id) in workers {
        if let Ok(id) = id {
            let used = threads::cpu_ms(*id).unwrap_or(0);
            println!("  {name:<7} nice {nice:>2}  {used:>4} ms of processor time");
        }
    }
}

fn echo(_: usize) {
    let mut lost = 0;
    loop {
        // Bounded, so that constant input cannot keep the rest of the loop
        // from running.
        for _ in 0..256 {
            let Some(byte) = INPUT.pop() else {
                break;
            };
            echo_byte(byte);
        }
        let now_lost = INPUT.lost();
        if now_lost != lost {
            println!("\n[lost {} bytes of input]", now_lost.wrapping_sub(lost));
            lost = now_lost;
        }
        threads::sleep_ms(10);
    }
}

// WHY: only printable characters go back out. Anything else could be a
// control sequence that makes the terminal on the other end misbehave.
fn echo_byte(byte: u8) {
    match byte {
        b'\r' | b'\n' => println!(),
        b' '..=b'~' => board::uart::send(byte),
        _ => board::uart::send(b'?'),
    }
}
