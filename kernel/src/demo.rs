//! What the kernel starts: a program that starts two more, a file system
//! for each disk, and the shell (D94 to D100).
use alloc::vec::Vec;

use crate::console::println;
use crate::tickets::Ticket;
use crate::{disk, keeper, programs, threads};

/// What the demo program and each file system may use (D69).
const PROGRAM_LIMIT: usize = 256 << 10;
/// What the shell may use, including what it lends its commands.
const SHELL_LIMIT: usize = 1 << 20;

/// The shell's commands and what each is given (D95, D100): `folder` and
/// `file` the one named on the line, `programs` the program list, `text`
/// nothing but its text. Its start tickets follow its first three tickets,
/// in this order.
const COMMANDS: &[(&str, &str)] = &[
    ("ls", "folder"),
    ("cat", "file"),
    ("ps", "programs"),
    ("echo", "text"),
    // A command that never ends, for Ctrl-C, and one that tries what a
    // command should not be able to do.
    #[cfg(feature = "test-shell")]
    ("spin", "text"),
    #[cfg(feature = "test-shell")]
    ("shell_attacks", "programs"),
];

pub fn start() {
    // It starts the other two itself, giving each only what it should have.
    let tickets = |name| programs::built_in(name).map(Ticket::Start);
    let (Some(hello), Some(intruder)) = (tickets("hello"), tickets("intruder")) else {
        panic!("the demo programs are missing");
    };
    match programs::start("launcher", PROGRAM_LIMIT, &[Ticket::Print, hello, intruder]) {
        // Waited for, so that its lines come before the shell's.
        Ok(started) => wait_for(started.id),
        Err(why) => panic!("cannot start the launcher: {why:?}"),
    }
    // A copy of the file system for each disk (D89). Without a usable card
    // the rest goes on.
    let memory = programs::start_file_system(PROGRAM_LIMIT, disk::MEMORY);
    let card = match disk::start_card() {
        Ok(section) => {
            println!(
                "SD card: reading its data section ({} blocks from block {})",
                section.count, section.first
            );
            Some(programs::start_file_system(PROGRAM_LIMIT, disk::CARD))
        }
        Err(why) => {
            println!("SD card: not used: {why}");
            None
        }
    };
    // Test builds without a card get a file system that never answers in
    // its place, to show that the shell gives up waiting (D106).
    #[cfg(feature = "test-shell")]
    let card = card.or_else(|| {
        let point = crate::talk::new_point()?;
        programs::start("deaf_server", PROGRAM_LIMIT, &[Ticket::Serve(point)]).ok()?;
        Some(Ticket::Talk { point, badge: 0 })
    });
    #[cfg(feature = "test-shell")]
    crate::keyscan::start();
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
    #[cfg(any(feature = "test-thread-panic", feature = "test-thread-overflow"))]
    broken();

    let mut text = Vec::new();
    for (name, kind) in COMMANDS {
        if !text.is_empty() {
            text.push(b' ');
        }
        text.extend_from_slice(name.as_bytes());
        text.push(b':');
        text.extend_from_slice(kind.as_bytes());
    }
    // Fresh tickets for every start of the shell (D99).
    let shell_tickets = || {
        let mut list = Vec::from([Ticket::Print, Ticket::Keyboard, Ticket::Programs]);
        #[cfg(feature = "test-shell-restart")]
        {
            list[1] = Ticket::Print;
        }
        for (name, _) in COMMANDS {
            match programs::built_in(name) {
                Some(number) => list.push(Ticket::Start(number)),
                None => panic!("the {name} program is missing"),
            }
        }
        list.push(memory);
        list.extend(card);
        list
    };
    keeper::keep("shell", SHELL_LIMIT, &shell_tickets, &text);
}

fn wait_for(id: minios_core::process::ProcId) {
    while threads::cpu_ms(id).is_some() {
        threads::sleep_ms(10);
    }
}

/// A thread that crashes, for the tests that the whole machine stops.
#[cfg(any(feature = "test-thread-panic", feature = "test-thread-overflow"))]
fn broken() {
    let entry: threads::Entry = |_| {
        #[cfg(feature = "test-thread-panic")]
        panic!("deliberate thread crash");
        #[cfg(feature = "test-thread-overflow")]
        {
            let here = 0_u8;
            println!("stack {:#018x}", (&raw const here).addr());
            crate::sabotage::recurse(0);
        }
    };
    if let Err(why) = threads::spawn("broken", 0, entry, 0) {
        panic!("cannot start broken: {why:?}");
    }
    loop {
        threads::sleep_ms(1000);
    }
}
