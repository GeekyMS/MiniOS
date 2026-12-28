//! Programs: code the kernel does not trust, running at EL0 in their own
//! memory. Each has a kernel thread that runs it and serves its requests.
use alloc::vec::Vec;
use core::fmt;
use core::sync::atomic::{AtomicUsize, Ordering};

use minios_core::manager::ManagerError;
use minios_core::process::ProcId;

use crate::allowance::Allowance;
use crate::arch::lock::Lock;
use crate::arch::programs as images;
use crate::arch::timer::{now_us, uptime_ms};
use crate::arch::{self, Context, Stopped};
use crate::console::println;
use crate::disk::{self, DiskError};
use crate::elf::{ElfError, Image};
use crate::paging::PAGE;
use crate::requests::{
    self, MAX_ENTRY, MAX_KEYS, MAX_MESSAGE, MAX_TEXT, MAX_WRITE, Refusal, Request,
};
use crate::space::{Code, Space, SpaceError};
use crate::talk::{self, Message};
use crate::tickets::{Ticket, Tickets};
use crate::{keyboard, threads};

/// Release builds say only why a program ended, not where (D52).
const DETAILED: bool = cfg!(debug_assertions) && !cfg!(feature = "test-release-report");

/// A built-in program: plain assembly code, or a program file written in
/// Rust that the loader checks before every start (D85).
#[derive(Clone, Copy)]
enum Kind {
    Flat(fn() -> &'static [u8]),
    Elf(&'static [u8]),
}

macro_rules! elf {
    ($name:literal) => {
        Kind::Elf(include_bytes!(concat!(env!("OUT_DIR"), "/", $name)))
    };
}

/// The programs built into the kernel (D78). A start ticket names one by its
/// place in this list.
static BUILT_IN: &[(&str, Kind)] = &[
    ("hello", Kind::Flat(images::hello)),
    ("intruder", Kind::Flat(images::intruder)),
    ("launcher", Kind::Flat(images::launcher)),
    ("fs", elf!("fs")),
    ("librarian", elf!("librarian")),
    ("reader", elf!("reader")),
    #[cfg(feature = "test-programs")]
    ("writable_code", elf!("writable_code")),
    #[cfg(feature = "test-programs")]
    ("fs_attacks", elf!("fs_attacks")),
    #[cfg(feature = "test-programs")]
    ("bad_server", elf!("bad_server")),
    #[cfg(feature = "test-programs")]
    ("stranded", elf!("stranded")),
    #[cfg(feature = "test-programs")]
    ("block_attacks", elf!("block_attacks")),
    ("shell", elf!("shell")),
    ("ls", elf!("ls")),
    ("cat", elf!("cat")),
    ("ps", elf!("ps")),
    ("echo", elf!("echo")),
    #[cfg(feature = "test-shell")]
    ("shell_attacks", elf!("shell_attacks")),
    #[cfg(feature = "test-shell")]
    ("deaf_server", elf!("deaf_server")),
    #[cfg(feature = "test-programs")]
    ("late_server", elf!("late_server")),
    #[cfg(feature = "test-programs")]
    ("patient", elf!("patient")),
    #[cfg(feature = "test-programs")]
    ("chatty", elf!("chatty")),
    #[cfg(feature = "test-programs")]
    ("secret", elf!("secret")),
    #[cfg(feature = "test-programs")]
    ("peek", elf!("peek")),
    #[cfg(feature = "test-programs")]
    ("chains", elf!("chains")),
    #[cfg(feature = "test-programs")]
    ("sleeper", elf!("sleeper")),
    #[cfg(feature = "test-programs")]
    ("deserter", elf!("deserter")),
    #[cfg(any(feature = "test-programs", feature = "test-peek-program"))]
    ("nap", Kind::Flat(images::nap)),
    #[cfg(feature = "test-programs")]
    ("read_kernel", Kind::Flat(images::read_kernel)),
    #[cfg(feature = "test-programs")]
    ("write_kernel", Kind::Flat(images::write_kernel)),
    #[cfg(feature = "test-programs")]
    ("run_kernel", Kind::Flat(images::run_kernel)),
    #[cfg(feature = "test-programs")]
    ("read_nothing", Kind::Flat(images::read_nothing)),
    #[cfg(feature = "test-programs")]
    ("write_code", Kind::Flat(images::write_code)),
    #[cfg(feature = "test-programs")]
    ("run_data", Kind::Flat(images::run_data)),
    #[cfg(feature = "test-programs")]
    ("run_stack", Kind::Flat(images::run_stack)),
    #[cfg(feature = "test-programs")]
    ("overflow_stack", Kind::Flat(images::overflow_stack)),
    #[cfg(feature = "test-programs")]
    ("mask_interrupts", Kind::Flat(images::mask_interrupts)),
    #[cfg(feature = "test-programs")]
    (
        "read_system_register",
        Kind::Flat(images::read_system_register),
    ),
    #[cfg(feature = "test-programs")]
    ("change_page_tables", Kind::Flat(images::change_page_tables)),
    #[cfg(feature = "test-programs")]
    ("call_el2", Kind::Flat(images::call_el2)),
    #[cfg(feature = "test-programs")]
    ("call_el3", Kind::Flat(images::call_el3)),
    #[cfg(feature = "test-programs")]
    ("return_to_kernel", Kind::Flat(images::return_to_kernel)),
    #[cfg(feature = "test-programs")]
    ("wait_for_interrupt", Kind::Flat(images::wait_for_interrupt)),
    #[cfg(feature = "test-programs")]
    ("flush_caches", Kind::Flat(images::flush_caches)),
    #[cfg(feature = "test-programs")]
    ("zero_cache_line", Kind::Flat(images::zero_cache_line)),
    #[cfg(feature = "test-programs")]
    ("read_clock", Kind::Flat(images::read_clock)),
    #[cfg(feature = "test-programs")]
    ("read_cycle_counter", Kind::Flat(images::read_cycle_counter)),
    #[cfg(feature = "test-programs")]
    ("use_floating_point", Kind::Flat(images::use_floating_point)),
    #[cfg(feature = "test-programs")]
    ("breakpoint", Kind::Flat(images::breakpoint)),
    #[cfg(feature = "test-programs")]
    ("misaligned_jump", Kind::Flat(images::misaligned_jump)),
    #[cfg(feature = "test-programs")]
    ("bad_requests", Kind::Flat(images::bad_requests)),
    #[cfg(feature = "test-programs")]
    ("registers", Kind::Flat(images::registers)),
    #[cfg(feature = "test-programs")]
    ("greedy", Kind::Flat(images::greedy)),
    #[cfg(any(feature = "test-programs", feature = "test-shell"))]
    ("spin", Kind::Flat(images::spin)),
    #[cfg(feature = "test-programs")]
    ("spoof", Kind::Flat(images::spoof)),
    #[cfg(feature = "test-programs")]
    ("snoop", Kind::Flat(images::snoop)),
    #[cfg(feature = "test-programs")]
    ("fuzz", Kind::Flat(images::fuzz)),
    #[cfg(feature = "test-programs")]
    ("quiet", Kind::Flat(images::quiet)),
    #[cfg(feature = "test-programs")]
    ("no_tickets", Kind::Flat(images::no_tickets)),
    #[cfg(feature = "test-programs")]
    ("parent", Kind::Flat(images::parent)),
    #[cfg(feature = "test-programs")]
    ("child_no_print", Kind::Flat(images::child_no_print)),
    #[cfg(feature = "test-programs")]
    ("child_print", Kind::Flat(images::child_print)),
    #[cfg(feature = "test-programs")]
    ("orphan_maker", Kind::Flat(images::orphan_maker)),
    #[cfg(feature = "test-programs")]
    ("bomb", Kind::Flat(images::bomb)),
    #[cfg(feature = "test-programs")]
    ("recycler", Kind::Flat(images::recycler)),
];

/// The number of a built-in program, for a start ticket.
pub fn built_in(name: &str) -> Option<u8> {
    let at = BUILT_IN.iter().position(|(n, _)| *n == name)?;
    u8::try_from(at).ok()
}

/// How a program ended, as its starter learns it (D77).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Exited(u64),
    Failed,
    Stopped,
}

/// Every program that exists, and who started it.
struct Record {
    key: usize,
    name: &'static str,
    /// The memory it may use, in bytes.
    limit: usize,
    /// Its kernel thread, once started.
    thread: Option<ProcId>,
    starter: Option<usize>,
    /// Set when its starter ends (D76) or stops it (D98).
    must_end: bool,
    /// Set when its starter stopped it.
    stopped: bool,
    /// Set once it has ended and given its memory back.
    outcome: Option<Outcome>,
}

static RECORDS: Lock<Vec<Record>> = Lock::new(Vec::new());

struct Program {
    key: usize,
    name: &'static str,
    space: Space,
    context: Context,
    tickets: Tickets,
    /// Its kernel thread, once running.
    thread: Option<ProcId>,
    /// The talking point, caller and call of the last message it received
    /// and has not answered yet.
    held: Option<(u8, usize, u64)>,
    /// How much it may still print before it has to wait (D107).
    allowance: Allowance,
    /// The line of text it was started with (D100).
    text: Vec<u8>,
}

/// Programs that are ready but whose thread has not picked them up yet.
static WAITING: Lock<Vec<(usize, Program)>> = Lock::new(Vec::new());
static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Where a new program's memory went. Only tests look.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct Started {
    pub id: ProcId,
    key: usize,
    pub code: usize,
    pub stack_top: usize,
    pub extra: usize,
}

/// Only shown in reports.
#[allow(dead_code)]
#[derive(Debug)]
pub enum StartError {
    NoSuchProgram,
    /// The loader refused its file (D85).
    BadProgram(ElfError),
    Memory(SpaceError),
    Thread(ManagerError),
}

/// Starts a built-in program for the kernel, with these tickets and `limit`
/// bytes of memory in all (D69). Anything missing is refused, never a crash
/// (D57).
pub fn start(name: &str, limit: usize, tickets: &[Ticket]) -> Result<Started, StartError> {
    start_with(name, limit, tickets, &[])
}

/// Like `start`, also handing the program a line of text (D100).
pub fn start_with(
    name: &str,
    limit: usize,
    tickets: &[Ticket],
    text: &[u8],
) -> Result<Started, StartError> {
    let number = built_in(name).ok_or(StartError::NoSuchProgram)?;
    let no_memory = || StartError::Memory(SpaceError::NoMemory);
    let mut copy = Vec::new();
    copy.try_reserve_exact(text.len())
        .map_err(|_| no_memory())?;
    copy.extend_from_slice(text.get(..MAX_TEXT).unwrap_or(text));
    launch(number, limit, Tickets::of(tickets), None, copy)
}

/// The starter the kernel's own checks stand for, when they want to learn
/// how a program ended. No program has this key.
#[cfg(feature = "test-programs")]
const CHECKS: usize = usize::MAX;

/// Like `start_with`, for the kernel's checks: `ended` then says how it
/// ended.
#[cfg(feature = "test-programs")]
pub fn start_watched(
    name: &str,
    limit: usize,
    tickets: &[Ticket],
    text: &[u8],
) -> Result<Started, StartError> {
    let number = built_in(name).ok_or(StartError::NoSuchProgram)?;
    launch(
        number,
        limit,
        Tickets::of(tickets),
        Some(CHECKS),
        text.to_vec(),
    )
}

/// Whether a program of this name is running.
#[cfg(feature = "test-programs")]
pub fn is_running(name: &str) -> bool {
    RECORDS.with(|r| r.iter().any(|x| x.name == name && x.outcome.is_none()))
}

/// Waits up to `ms` for a program `start_watched` started, and says how it
/// ended, or `None` if it has not.
#[cfg(feature = "test-programs")]
pub fn ended_within(started: &Started, ms: u64) -> Option<Outcome> {
    let until = uptime_ms().saturating_add(ms);
    loop {
        let outcome = RECORDS.with(|r| {
            let at = r
                .iter()
                .position(|x| x.key == started.key && x.outcome.is_some())?;
            r.swap_remove(at).outcome
        });
        if outcome.is_some() || uptime_ms() >= until {
            return outcome;
        }
        threads::sleep_ms(10);
    }
}

/// Starts a copy of the file system program on one disk (D33, D84, D89).
/// Returns a ticket for the whole disk.
pub fn start_file_system(limit: usize, disk: u8) -> Ticket {
    let Some(point) = talk::new_point() else {
        panic!("no talking point for the file system");
    };
    let tickets = [Ticket::Serve(point), Ticket::Disk(disk)];
    if let Err(why) = start("fs", limit, &tickets) {
        panic!("cannot start the file system: {why:?}");
    }
    Ticket::Talk { point, badge: 0 }
}

fn launch(
    number: u8,
    limit: usize,
    tickets: Tickets,
    starter: Option<usize>,
    text: Vec<u8>,
) -> Result<Started, StartError> {
    let &(name, kind) = BUILT_IN
        .get(usize::from(number))
        .ok_or(StartError::NoSuchProgram)?;
    let code = match kind {
        Kind::Flat(bytes) => Code::Flat(bytes()),
        Kind::Elf(bytes) => Code::Elf(Image::check(bytes).map_err(StartError::BadProgram)?),
    };
    let space = Space::new(&code, limit).map_err(StartError::Memory)?;
    let layout = *space.layout();
    let entry = layout.code + code.entry();
    let context = Context::new(entry, layout.stack_top, space.register());
    let key = NEXT.fetch_add(1, Ordering::Relaxed);
    let no_memory = || StartError::Memory(SpaceError::NoMemory);
    RECORDS.with(|r| {
        r.try_reserve(1).map_err(|_| no_memory())?;
        r.push(Record {
            key,
            name,
            limit,
            thread: None,
            starter,
            must_end: false,
            stopped: false,
            outcome: None,
        });
        Ok(())
    })?;
    let program = Program {
        key,
        name,
        space,
        context,
        tickets,
        thread: None,
        held: None,
        allowance: Allowance::new(),
        text,
    };
    let waiting = WAITING.with(|w| {
        w.try_reserve(1).map_err(|_| no_memory())?;
        w.push((key, program));
        Ok(())
    });
    let spawned =
        waiting.and_then(|()| threads::spawn(name, 0, run, key).map_err(StartError::Thread));
    match spawned {
        Ok(id) => {
            RECORDS.with(|r| {
                if let Some(x) = r.iter_mut().find(|x| x.key == key) {
                    x.thread = Some(id);
                }
            });
            Ok(Started {
                id,
                key,
                code: layout.code,
                stack_top: layout.stack_top,
                extra: layout.extra,
            })
        }
        Err(e) => {
            drop(take(key));
            RECORDS.with(|r| r.retain(|x| x.key != key));
            Err(e)
        }
    }
}

fn take(key: usize) -> Option<Program> {
    WAITING.with(|w| {
        let at = w.iter().position(|(k, _)| *k == key)?;
        Some(w.swap_remove(at).1)
    })
}

/// The thread of one program.
fn run(key: usize) {
    let Some(mut program) = take(key) else {
        return;
    };
    program.thread = threads::current();
    // Before it can wait for anything, so that whoever ends it can wake it.
    RECORDS.with(|r| {
        if let Some(x) = r.iter_mut().find(|x| x.key == key) {
            x.thread = program.thread;
        }
    });
    let ending = program.run();

    // Whoever waits on a point it served is told, and its own message, if
    // it was waiting for an answer, is dropped (D86).
    for point in program.tickets.served() {
        talk::close(point);
    }
    talk::forget(key);

    // Everything it started ends with it (D76), before it gives its memory
    // back, so that no program outlives the one responsible for it.
    RECORDS.with(|r| {
        for x in r.iter_mut().filter(|x| x.starter == Some(key)) {
            x.must_end = true;
        }
    });
    wake_where(|x| x.starter == Some(key));
    // Each one wakes this thread as it ends.
    while RECORDS.with(|r| {
        r.iter()
            .any(|x| x.starter == Some(key) && x.outcome.is_none())
    }) {
        threads::pause(threads::FOREVER);
    }
    RECORDS.with(|r| r.retain(|x| x.starter != Some(key)));

    println!("program {} ended: {ending}", program.name);
    // Gives back all its memory, wiped (D58).
    drop(program);
    let outcome = match ending {
        Ending::Exited(code) => Outcome::Exited(code),
        Ending::Failed { .. } => Outcome::Failed,
        Ending::Stopped { .. } => Outcome::Stopped,
    };
    // Its starter learns how it ended. The kernel does not wait.
    let starter = RECORDS.with(|r| match r.iter_mut().find(|x| x.key == key) {
        Some(x) if x.starter.is_some() => {
            x.outcome = Some(outcome);
            x.starter
        }
        _ => {
            r.retain(|x| x.key != key);
            None
        }
    });
    if let Some(starter) = starter {
        wake_where(|x| x.key == starter);
    }
}

/// Wakes the threads of the running programs `pick` chooses, so that they
/// notice what changed. Outside the lock, since waking may switch threads.
fn wake_where(pick: impl Fn(&Record) -> bool) {
    // WHY: one at a time, in order of key, so that waking needs neither
    // memory nor a list on the stack, and nobody is skipped if the list
    // changes meanwhile. A missed wake would leave a program waiting for
    // ever.
    let mut after = None;
    while let Some((key, thread)) = RECORDS.with(|r| {
        r.iter()
            .filter(|x| x.outcome.is_none() && after.is_none_or(|a| x.key > a) && pick(x))
            .min_by_key(|x| x.key)
            .map(|x| (x.key, x.thread))
    }) {
        after = Some(key);
        if let Some(thread) = thread {
            threads::wake(thread);
        }
    }
}

/// Waits until `until_us` of uptime, or until it must end.
fn wait_until(key: usize, until_us: u64) {
    loop {
        let now = now_us();
        if now >= until_us || must_end(key) {
            return;
        }
        threads::pause((until_us - now).div_ceil(1000));
    }
}

fn must_end(key: usize) -> bool {
    RECORDS.with(|r| r.iter().any(|x| x.key == key && x.must_end))
}

/// Whether its starter stopped it, rather than ended itself.
fn was_stopped(key: usize) -> bool {
    RECORDS.with(|r| r.iter().any(|x| x.key == key && x.stopped))
}

enum Ending {
    Exited(u64),
    Failed {
        why: &'static str,
        pc: u64,
        address: u64,
    },
    /// Its starter ended (D76), or stopped it (D98).
    Stopped {
        asked: bool,
    },
}

impl fmt::Display for Ending {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Ending::Exited(code) => write!(f, "exited with code {code}"),
            Ending::Stopped { asked: false } => write!(f, "its starter ended"),
            Ending::Stopped { asked: true } => write!(f, "stopped by its starter"),
            Ending::Failed { why, .. } if !DETAILED => write!(f, "{why}"),
            Ending::Failed { why, pc, address } => {
                write!(f, "{why} (at {pc:#x}, address {address:#x})")
            }
        }
    }
}

impl Program {
    fn run(&mut self) -> Ending {
        loop {
            if must_end(self.key) {
                return Ending::Stopped {
                    asked: was_stopped(self.key),
                };
            }
            let space = &self.space;
            match arch::run_program(&mut self.context, |a| space.is_stack_guard(a)) {
                Stopped::Interrupted => continue,
                Stopped::Fault(why) => {
                    return Ending::Failed {
                        why,
                        pc: self.context.pc,
                        address: self.context.address,
                    };
                }
                Stopped::Request => {}
            }
            let x = &self.context.x;
            let request = requests::decode(x[8], [x[0], x[1], x[2], x[3], x[4]]);
            let answer = match request {
                Ok(Request::Exit(code)) => return Ending::Exited(code),
                Ok(request) => self.serve(request),
                Err(refusal) => Err(refusal),
            };
            let (first, second) = answer.unwrap_or_else(|r| (r.answer(), 0));
            self.context.x[0] = first;
            if request.is_ok_and(|r| r.answers_twice()) {
                self.context.x[1] = second;
            }
        }
    }

    /// Carries out a request. The answer goes in x0, and for wait also x1.
    fn serve(&mut self, request: Request) -> Result<(u64, u64), Refusal> {
        let one = |value: u64| Ok((value, 0));
        match request {
            Request::Exit(_) => one(0),
            Request::Write {
                ticket,
                address,
                length,
            } => match self.tickets.get(ticket) {
                Some(Ticket::Print) => one(self.write(address, length as usize)?),
                _ => Err(Refusal::NoTicket),
            },
            Request::GiveWay => {
                threads::give_way();
                one(0)
            }
            Request::Sleep { ms } => {
                wait_until(self.key, now_us().saturating_add(ms.saturating_mul(1000)));
                one(0)
            }
            Request::Grow { pages } => match self.space.grow(pages as usize) {
                Ok(address) => one(address as u64),
                Err(e) => Err(refusal(e)),
            },
            Request::Start {
                ticket,
                limit,
                chosen,
            } => one(self.start(ticket, limit, chosen, Vec::new())?),
            Request::Wait { ticket } => self.wait(ticket, true),
            Request::Check { ticket } => self.wait(ticket, false),
            Request::Call {
                ticket,
                address,
                length,
                room,
                ms,
            } => self.call(ticket, address, length as usize, room as usize, ms),
            Request::Receive {
                ticket,
                address,
                room,
            } => self.receive(ticket, address, room as usize),
            Request::Reply {
                ticket,
                address,
                length,
                give,
            } => one(self.reply(ticket, address, length as usize, give)?),
            Request::Drop { ticket } => match self.tickets.give_up(ticket) {
                Some(_) => one(0),
                None => Err(Refusal::NoTicket),
            },
            Request::ReadBlock {
                ticket,
                block,
                address,
            } => self.read_block(ticket, block, address),
            Request::StartWith {
                ticket,
                limit,
                chosen,
                text,
                length,
            } => {
                let text = self.copy_in(text, length as usize)?;
                one(self.start(ticket, limit, chosen, text)?)
            }
            Request::Text { address, room } => one(self.text(address, room as usize)?),
            Request::ReadKeys {
                ticket,
                address,
                room,
                ms,
            } => one(self.read_keys(ticket, address, room as usize, ms)?),
            Request::Show {
                ticket,
                address,
                length,
            } => one(self.show(ticket, address, length as usize)?),
            Request::Stop { ticket } => one(self.stop(ticket)?),
            Request::ListPrograms {
                ticket,
                index,
                address,
                room,
            } => one(self.list(ticket, index, address, room as usize)?),
        }
    }

    /// Copies the text it was started with into its memory.
    fn text(&mut self, address: u64, room: usize) -> Result<u64, Refusal> {
        if self.text.len() > room {
            return Err(Refusal::TooBig);
        }
        self.space
            .write(address, &self.text)
            .map_err(|_| Refusal::BadAddress)?;
        Ok(self.text.len() as u64)
    }

    /// Hands over typed keys, waiting up to `ms` for the first (D94).
    fn read_keys(
        &mut self,
        ticket: u64,
        address: u64,
        room: usize,
        ms: u64,
    ) -> Result<u64, Refusal> {
        let Some(Ticket::Keyboard) = self.tickets.get(ticket) else {
            return Err(Refusal::NoTicket);
        };
        let bad = |_| Refusal::BadAddress;
        // Checked first, so that no typed key is taken and then lost.
        self.space.check_write(address, room).map_err(bad)?;
        let mut keys = [0; MAX_KEYS];
        let keys = keys.get_mut(..room).ok_or(Refusal::TooBig)?;
        let until = uptime_ms().saturating_add(ms);
        // Woken when keys arrive, and when it must end.
        let thread = self.thread.ok_or(Refusal::NoMemory)?;
        keyboard::wait_for_keys(thread);
        let n = loop {
            let n = keyboard::take(keys);
            let now = uptime_ms();
            if n > 0 || now >= until || must_end(self.key) {
                break n;
            }
            threads::pause(until - now);
        };
        keyboard::stop_waiting(thread);
        let typed = keys.get(..n).unwrap_or_default();
        let written = self.space.write(address, typed).map_err(bad);
        // Typed input may be a password: no copy is left behind.
        keys.fill(0);
        core::hint::black_box(&keys);
        written?;
        Ok(n as u64)
    }

    /// Shows the shell's echo and prompt, untagged (D94). Control bytes
    /// other than new line and backspace are replaced.
    fn show(&mut self, ticket: u64, address: u64, length: usize) -> Result<u64, Refusal> {
        let Some(Ticket::Keyboard) = self.tickets.get(ticket) else {
            return Err(Refusal::NoTicket);
        };
        let mut text = [0; MAX_WRITE];
        let text = text.get_mut(..length).ok_or(Refusal::TooBig)?;
        self.space
            .read(address, text)
            .map_err(|_| Refusal::BadAddress)?;
        for byte in text.iter_mut() {
            *byte = requests::shown(*byte);
        }
        self.pace(length);
        let text = core::str::from_utf8(text).unwrap_or("?");
        crate::console::print(format_args!("{text}"));
        Ok(length as u64)
    }

    /// Stops a program this one started, at once (D98). Its own programs
    /// end with it (D76).
    fn stop(&mut self, ticket: u64) -> Result<u64, Refusal> {
        let Some(Ticket::Child { key, .. }) = self.tickets.get(ticket) else {
            return Err(Refusal::NoTicket);
        };
        RECORDS.with(|r| {
            if let Some(x) = r.iter_mut().find(|x| x.key == key && x.outcome.is_none()) {
                x.must_end = true;
                x.stopped = true;
            }
        });
        // Its thread may be waiting for something that will never come.
        wake_where(|x| x.key == key);
        Ok(0)
    }

    /// Describes the running program at `index` (D97): its number, whether
    /// it is ending, its memory limit in KB, its processor time in ms, and
    /// its name. Never an address. Answers the length, 0 past the last.
    fn list(&mut self, ticket: u64, index: u64, address: u64, room: usize) -> Result<u64, Refusal> {
        let Some(Ticket::Programs) = self.tickets.get(ticket) else {
            return Err(Refusal::NoTicket);
        };
        let found = RECORDS.with(|r| {
            let index = usize::try_from(index).ok()?;
            let x = r.iter().filter(|x| x.outcome.is_none()).nth(index)?;
            Some((x.key, x.must_end, x.limit, x.thread, x.name))
        });
        let Some((key, ending, limit, thread, name)) = found else {
            return Ok(0);
        };
        // Outside the lock: the scheduler has its own.
        let cpu = thread.and_then(threads::cpu_ms).unwrap_or(0);
        let entry = describe(key, ending, limit, cpu, name);
        let entry = entry.as_slice();
        if entry.len() > room {
            return Err(Refusal::TooBig);
        }
        self.space
            .write(address, entry)
            .map_err(|_| Refusal::BadAddress)?;
        Ok(entry.len() as u64)
    }

    /// Sends a message and waits up to `ms` for the answer (D80, D106).
    /// Answers its length, and the number of a ticket handed over with it,
    /// or `u64::MAX`.
    fn call(
        &mut self,
        ticket: u64,
        address: u64,
        length: usize,
        room: usize,
        ms: u64,
    ) -> Result<(u64, u64), Refusal> {
        let Some(Ticket::Talk { point, badge }) = self.tickets.get(ticket) else {
            return Err(Refusal::NoTicket);
        };
        // Refused now, before the server does any work for nothing.
        let bad = |_| Refusal::BadAddress;
        self.space.check_write(address, room).map_err(bad)?;
        let bytes = self.copy_in(address, length)?;
        let thread = self.thread.ok_or(Refusal::NoMemory)?;
        let message = Message {
            caller: self.key,
            call: 0,
            badge,
            bytes,
        };
        let until = uptime_ms().saturating_add(ms);
        talk::send(point, self.key, thread, message)?;
        let answer = loop {
            if let Some(answer) = talk::answer_for(self.key) {
                break answer;
            }
            let now = uptime_ms();
            if must_end(self.key) || now >= until {
                // Its message and any later answer are thrown away. If it
                // must end, its own run loop ends it next.
                talk::forget(self.key);
                return Err(match must_end(self.key) {
                    true => Refusal::NoServer,
                    false => Refusal::TimedOut,
                });
            }
            // Woken by the answer, by its server ending, or when it must end.
            threads::pause(until - now);
        };
        let (bytes, give) = answer?;
        if bytes.len() > room {
            return Err(Refusal::TooBig);
        }
        self.space.write(address, &bytes).map_err(bad)?;
        let given = match give {
            Some(badge) => self
                .tickets
                .add(Ticket::Talk { point, badge })
                .ok_or(Refusal::NoRoom)?,
            None => u64::MAX,
        };
        Ok((bytes.len() as u64, given))
    }

    /// Waits for a message on a point it serves. Answers its length and the
    /// number stamped on the caller's ticket (D81).
    fn receive(&mut self, ticket: u64, address: u64, room: usize) -> Result<(u64, u64), Refusal> {
        let Some(Ticket::Serve(point)) = self.tickets.get(ticket) else {
            return Err(Refusal::NoTicket);
        };
        let bad = |_| Refusal::BadAddress;
        self.space.check_write(address, room).map_err(bad)?;
        // A caller it never answered is not left waiting for ever.
        if let Some((_, caller, call)) = self.held.take() {
            talk::answer(caller, call, Err(Refusal::NoServer));
        }
        let thread = self.thread.ok_or(Refusal::NoMemory)?;
        loop {
            match talk::take(point, thread) {
                Some(m) if m.bytes.len() > room => {
                    talk::answer(m.caller, m.call, Err(Refusal::TooBig));
                }
                Some(m) => {
                    self.space.write(address, &m.bytes).map_err(bad)?;
                    self.held = Some((point, m.caller, m.call));
                    return Ok((m.bytes.len() as u64, m.badge));
                }
                None if must_end(self.key) => return Err(Refusal::NoCaller),
                // Woken by the next message, or when it must end.
                None => threads::pause(threads::FOREVER),
            }
        }
    }

    /// Answers the message it holds (D80), maybe with a new ticket (D87).
    fn reply(
        &mut self,
        ticket: u64,
        address: u64,
        length: usize,
        give: Option<u64>,
    ) -> Result<u64, Refusal> {
        let Some(Ticket::Serve(point)) = self.tickets.get(ticket) else {
            return Err(Refusal::NoTicket);
        };
        match self.held {
            Some((held, _, _)) if held == point => {}
            _ => return Err(Refusal::NoCaller),
        }
        let bytes = self.copy_in(address, length)?;
        if let Some((_, caller, call)) = self.held.take() {
            talk::answer(caller, call, Ok((bytes, give)));
        }
        Ok(0)
    }

    /// Copies `length` bytes of the program's memory into the kernel.
    fn copy_in(&mut self, address: u64, length: usize) -> Result<Vec<u8>, Refusal> {
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(length.min(MAX_MESSAGE))
            .map_err(|_| Refusal::NoMemory)?;
        bytes.resize(length.min(MAX_MESSAGE), 0);
        self.space
            .read(address, &mut bytes)
            .map_err(|_| Refusal::BadAddress)?;
        Ok(bytes)
    }

    /// Copies one block of the disk its ticket names into the program
    /// (D84, D89). Answers 0, and how many blocks there are.
    fn read_block(&mut self, ticket: u64, block: u64, address: u64) -> Result<(u64, u64), Refusal> {
        let Some(Ticket::Disk(which)) = self.tickets.get(ticket) else {
            return Err(Refusal::NoTicket);
        };
        // Checked first, so a bad address costs no trip to the card.
        self.space
            .check_write(address, disk::BLOCK)
            .map_err(|_| Refusal::BadAddress)?;
        let mut bytes = [0; disk::BLOCK];
        let blocks = disk::read(which, block, &mut bytes).map_err(|e| match e {
            DiskError::OutOfRange => Refusal::TooBig,
            DiskError::NoDisk | DiskError::Failed => Refusal::DiskFailed,
        })?;
        self.space
            .write(address, &bytes)
            .map_err(|_| Refusal::BadAddress)?;
        Ok((0, blocks))
    }

    /// Starts the program a start ticket names, lending it part of this
    /// program's memory and some of its tickets (D69, D74).
    fn start(
        &mut self,
        ticket: u64,
        limit: u64,
        chosen: u64,
        text: Vec<u8>,
    ) -> Result<u64, Refusal> {
        let Some(Ticket::Start(number)) = self.tickets.get(ticket) else {
            return Err(Refusal::NoTicket);
        };
        let given = self.tickets.pass_on(chosen).ok_or(Refusal::NoTicket)?;
        let mut room = self.tickets.clone();
        let placeholder = Ticket::Child { key: 0, pages: 0 };
        room.add(placeholder).ok_or(Refusal::NoRoom)?;
        let pages = usize::try_from(limit).map_err(|_| Refusal::OverLimit)? / PAGE;
        self.space.lend(pages).map_err(refusal)?;
        match launch(number, pages * PAGE, given, Some(self.key), text) {
            Ok(started) => {
                let child = Ticket::Child {
                    key: started.key,
                    pages,
                };
                // There was room a moment ago, and only this thread changes
                // the list.
                self.tickets.add(child).ok_or(Refusal::NoRoom)
            }
            Err(e) => {
                self.space.take_back(pages);
                Err(match e {
                    StartError::Memory(e) => refusal(e),
                    _ => Refusal::NoMemory,
                })
            }
        }
    }

    /// Waits for a program this one started (D77). Answers 0 and its exit
    /// code, 1 if it failed, or 2 if it was stopped. Without `block`,
    /// answers 3 at once if it is still running.
    fn wait(&mut self, ticket: u64, block: bool) -> Result<(u64, u64), Refusal> {
        let Some(Ticket::Child { key, pages }) = self.tickets.get(ticket) else {
            return Err(Refusal::NoTicket);
        };
        loop {
            let outcome = RECORDS.with(|r| {
                let at = r.iter().position(|x| x.key == key && x.outcome.is_some())?;
                r.swap_remove(at).outcome
            });
            if let Some(outcome) = outcome {
                self.tickets.remove(ticket);
                self.space.take_back(pages);
                return Ok(match outcome {
                    Outcome::Exited(code) => (0, code),
                    Outcome::Failed => (1, 0),
                    Outcome::Stopped => (2, 0),
                });
            }
            if !block {
                return Ok((3, 0));
            }
            if must_end(self.key) {
                // Its own run loop ends it next.
                return Ok((2, 0));
            }
            // Woken when the program ends, or when this one must.
            threads::pause(threads::FOREVER);
        }
    }

    /// Waits until its printing allowance covers `bytes` (D107).
    fn pace(&mut self, bytes: usize) {
        let wait = self.allowance.take(now_us(), bytes as u64);
        if wait > 0 {
            wait_until(self.key, now_us().saturating_add(wait));
        }
    }

    /// Shows the program's text, every line tagged with its name, so that
    /// it can never pass for the kernel or another program.
    fn write(&mut self, address: u64, length: usize) -> Result<u64, Refusal> {
        let mut text = [0; MAX_WRITE];
        let text = text.get_mut(..length).ok_or(Refusal::TooBig)?;
        self.space
            .read(address, text)
            .map_err(|_| Refusal::BadAddress)?;
        self.pace(length);
        let shown = length - usize::from(text.last() == Some(&b'\n'));
        let text = text.get_mut(..shown).unwrap_or_default();
        if !text.is_empty() {
            for line in text.split_mut(|&b| b == b'\n') {
                // WHY: as with typed input, anything else could be a control
                // sequence for the terminal of whoever is watching.
                for byte in line.iter_mut() {
                    if !(b' '..=b'~').contains(byte) {
                        *byte = b'?';
                    }
                }
                let line = core::str::from_utf8(line).unwrap_or("?");
                println!("[{}] {line}", self.name);
            }
        }
        Ok(length as u64)
    }
}

/// One entry of the program list (D97), as `ps` reads it.
fn describe(key: usize, ending: bool, limit: usize, cpu: u64, name: &str) -> Entry {
    let mut e = Entry {
        bytes: [0; MAX_ENTRY],
        length: 0,
    };
    let number = u32::try_from(key).unwrap_or(u32::MAX);
    let kb = u32::try_from(limit >> 10).unwrap_or(u32::MAX);
    let ms = u32::try_from(cpu).unwrap_or(u32::MAX);
    e.put(&number.to_le_bytes());
    e.put(&[u8::from(ending)]);
    e.put(&kb.to_le_bytes());
    e.put(&ms.to_le_bytes());
    e.put(name.as_bytes());
    e
}

struct Entry {
    bytes: [u8; MAX_ENTRY],
    length: usize,
}

impl Entry {
    /// Adds what fits.
    fn put(&mut self, more: &[u8]) {
        for &b in more {
            if let Some(slot) = self.bytes.get_mut(self.length) {
                *slot = b;
                self.length += 1;
            }
        }
    }

    fn as_slice(&self) -> &[u8] {
        self.bytes.get(..self.length).unwrap_or_default()
    }
}

fn refusal(e: SpaceError) -> Refusal {
    match e {
        SpaceError::OverLimit => Refusal::OverLimit,
        SpaceError::TooBig => Refusal::TooBig,
        _ => Refusal::NoMemory,
    }
}
