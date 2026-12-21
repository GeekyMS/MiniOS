//! Programs: code the kernel does not trust, running at EL0 in their own
//! memory. Each has a kernel thread that runs it and serves its requests.
use alloc::vec::Vec;
use core::fmt;
use core::sync::atomic::{AtomicUsize, Ordering};

use minios_core::manager::ManagerError;
use minios_core::process::ProcId;

use crate::arch::lock::Lock;
use crate::arch::programs as images;
use crate::arch::{self, Context, Stopped};
use crate::console::println;
use crate::paging::PAGE;
use crate::requests::{self, MAX_WRITE, Refusal, Request};
use crate::space::{Space, SpaceError};
use crate::threads;
use crate::tickets::{Ticket, Tickets};

/// Release builds say only why a program ended, not where (D52).
const DETAILED: bool = cfg!(debug_assertions) && !cfg!(feature = "test-release-report");

/// How often a waiting program checks whether it should stop.
const CHECK_MS: u64 = 10;

/// The programs built into the kernel (D78). A start ticket names one by its
/// place in this list.
type Image = fn() -> &'static [u8];
static BUILT_IN: &[(&str, Image)] = &[
    ("hello", images::hello),
    ("intruder", images::intruder),
    ("launcher", images::launcher),
    #[cfg(any(feature = "test-programs", feature = "test-peek-program"))]
    ("nap", images::nap),
    #[cfg(feature = "test-programs")]
    ("read_kernel", images::read_kernel),
    #[cfg(feature = "test-programs")]
    ("write_kernel", images::write_kernel),
    #[cfg(feature = "test-programs")]
    ("run_kernel", images::run_kernel),
    #[cfg(feature = "test-programs")]
    ("read_nothing", images::read_nothing),
    #[cfg(feature = "test-programs")]
    ("write_code", images::write_code),
    #[cfg(feature = "test-programs")]
    ("run_data", images::run_data),
    #[cfg(feature = "test-programs")]
    ("run_stack", images::run_stack),
    #[cfg(feature = "test-programs")]
    ("overflow_stack", images::overflow_stack),
    #[cfg(feature = "test-programs")]
    ("mask_interrupts", images::mask_interrupts),
    #[cfg(feature = "test-programs")]
    ("read_system_register", images::read_system_register),
    #[cfg(feature = "test-programs")]
    ("change_page_tables", images::change_page_tables),
    #[cfg(feature = "test-programs")]
    ("call_el2", images::call_el2),
    #[cfg(feature = "test-programs")]
    ("call_el3", images::call_el3),
    #[cfg(feature = "test-programs")]
    ("return_to_kernel", images::return_to_kernel),
    #[cfg(feature = "test-programs")]
    ("wait_for_interrupt", images::wait_for_interrupt),
    #[cfg(feature = "test-programs")]
    ("flush_caches", images::flush_caches),
    #[cfg(feature = "test-programs")]
    ("zero_cache_line", images::zero_cache_line),
    #[cfg(feature = "test-programs")]
    ("read_clock", images::read_clock),
    #[cfg(feature = "test-programs")]
    ("read_cycle_counter", images::read_cycle_counter),
    #[cfg(feature = "test-programs")]
    ("use_floating_point", images::use_floating_point),
    #[cfg(feature = "test-programs")]
    ("breakpoint", images::breakpoint),
    #[cfg(feature = "test-programs")]
    ("misaligned_jump", images::misaligned_jump),
    #[cfg(feature = "test-programs")]
    ("bad_requests", images::bad_requests),
    #[cfg(feature = "test-programs")]
    ("registers", images::registers),
    #[cfg(feature = "test-programs")]
    ("greedy", images::greedy),
    #[cfg(feature = "test-programs")]
    ("spin", images::spin),
    #[cfg(feature = "test-programs")]
    ("spoof", images::spoof),
    #[cfg(feature = "test-programs")]
    ("snoop", images::snoop),
    #[cfg(feature = "test-programs")]
    ("fuzz", images::fuzz),
    #[cfg(feature = "test-programs")]
    ("quiet", images::quiet),
    #[cfg(feature = "test-programs")]
    ("no_tickets", images::no_tickets),
    #[cfg(feature = "test-programs")]
    ("parent", images::parent),
    #[cfg(feature = "test-programs")]
    ("child_no_print", images::child_no_print),
    #[cfg(feature = "test-programs")]
    ("child_print", images::child_print),
    #[cfg(feature = "test-programs")]
    ("orphan_maker", images::orphan_maker),
    #[cfg(feature = "test-programs")]
    ("bomb", images::bomb),
    #[cfg(feature = "test-programs")]
    ("recycler", images::recycler),
];

/// The number of a built-in program, for a start ticket.
pub fn built_in(name: &str) -> Option<u8> {
    let at = BUILT_IN.iter().position(|(n, _)| *n == name)?;
    u8::try_from(at).ok()
}

/// How a program ended, as its starter learns it (D77).
#[derive(Debug, Clone, Copy)]
enum Outcome {
    Exited(u64),
    Failed,
    Stopped,
}

/// Every program that exists, and who started it.
struct Record {
    key: usize,
    starter: Option<usize>,
    /// Set when its starter ends (D76).
    must_end: bool,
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
    Memory(SpaceError),
    Thread(ManagerError),
}

/// Starts a built-in program for the kernel, with these tickets and `limit`
/// bytes of memory in all (D69). Anything missing is refused, never a crash
/// (D57).
pub fn start(name: &str, limit: usize, tickets: &[Ticket]) -> Result<Started, StartError> {
    let number = built_in(name).ok_or(StartError::NoSuchProgram)?;
    launch(number, limit, Tickets::of(tickets), None)
}

fn launch(
    number: u8,
    limit: usize,
    tickets: Tickets,
    starter: Option<usize>,
) -> Result<Started, StartError> {
    let &(name, image) = BUILT_IN
        .get(usize::from(number))
        .ok_or(StartError::NoSuchProgram)?;
    let space = Space::new(image(), limit).map_err(StartError::Memory)?;
    let layout = *space.layout();
    let context = Context::new(layout.code, layout.stack_top, space.register());
    let key = NEXT.fetch_add(1, Ordering::Relaxed);
    let no_memory = || StartError::Memory(SpaceError::NoMemory);
    RECORDS.with(|r| {
        r.try_reserve(1).map_err(|_| no_memory())?;
        r.push(Record {
            key,
            starter,
            must_end: false,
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
    };
    let waiting = WAITING.with(|w| {
        w.try_reserve(1).map_err(|_| no_memory())?;
        w.push((key, program));
        Ok(())
    });
    let spawned =
        waiting.and_then(|()| threads::spawn(name, 0, run, key).map_err(StartError::Thread));
    match spawned {
        Ok(id) => Ok(Started {
            id,
            key,
            code: layout.code,
            stack_top: layout.stack_top,
            extra: layout.extra,
        }),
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
    let ending = program.run();

    // Everything it started ends with it (D76), before it gives its memory
    // back, so that no program outlives the one responsible for it.
    RECORDS.with(|r| {
        for x in r.iter_mut().filter(|x| x.starter == Some(key)) {
            x.must_end = true;
        }
    });
    while RECORDS.with(|r| {
        r.iter()
            .any(|x| x.starter == Some(key) && x.outcome.is_none())
    }) {
        threads::sleep_ms(CHECK_MS);
    }
    RECORDS.with(|r| r.retain(|x| x.starter != Some(key)));

    println!("program {} ended: {ending}", program.name);
    // Gives back all its memory, wiped (D58).
    drop(program);
    let outcome = match ending {
        Ending::Exited(code) => Outcome::Exited(code),
        Ending::Failed { .. } => Outcome::Failed,
        Ending::Stopped => Outcome::Stopped,
    };
    // Its starter learns how it ended. The kernel does not wait.
    RECORDS.with(|r| match r.iter_mut().find(|x| x.key == key) {
        Some(x) if x.starter.is_some() => x.outcome = Some(outcome),
        _ => r.retain(|x| x.key != key),
    });
}

fn must_end(key: usize) -> bool {
    RECORDS.with(|r| r.iter().any(|x| x.key == key && x.must_end))
}

enum Ending {
    Exited(u64),
    Failed {
        why: &'static str,
        pc: u64,
        address: u64,
    },
    /// Its starter ended (D76).
    Stopped,
}

impl fmt::Display for Ending {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Ending::Exited(code) => write!(f, "exited with code {code}"),
            Ending::Stopped => write!(f, "its starter ended"),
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
                return Ending::Stopped;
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
            let request = requests::decode(x[8], [x[0], x[1], x[2]]);
            let answer = match request {
                Ok(Request::Exit(code)) => return Ending::Exited(code),
                Ok(request) => self.serve(request),
                Err(refusal) => Err(refusal),
            };
            let (first, second) = answer.unwrap_or_else(|r| (r.answer(), 0));
            self.context.x[0] = first;
            if let Ok(Request::Wait { .. }) = request {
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
                // In steps, so that it notices when it must end.
                let mut left = ms;
                while left > 0 && !must_end(self.key) {
                    let step = left.min(CHECK_MS);
                    threads::sleep_ms(step);
                    left -= step;
                }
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
            } => one(self.start(ticket, limit, chosen)?),
            Request::Wait { ticket } => self.wait(ticket),
        }
    }

    /// Starts the program a start ticket names, lending it part of this
    /// program's memory and some of its tickets (D69, D74).
    fn start(&mut self, ticket: u64, limit: u64, chosen: u64) -> Result<u64, Refusal> {
        let Some(Ticket::Start(number)) = self.tickets.get(ticket) else {
            return Err(Refusal::NoTicket);
        };
        let given = self.tickets.pass_on(chosen).ok_or(Refusal::NoTicket)?;
        let mut room = self.tickets.clone();
        let placeholder = Ticket::Child { key: 0, pages: 0 };
        room.add(placeholder).ok_or(Refusal::NoRoom)?;
        let pages = usize::try_from(limit).map_err(|_| Refusal::OverLimit)? / PAGE;
        self.space.lend(pages).map_err(refusal)?;
        match launch(number, pages * PAGE, given, Some(self.key)) {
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
    /// code, 1 if it failed, or 2 if it was stopped.
    fn wait(&mut self, ticket: u64) -> Result<(u64, u64), Refusal> {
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
            if must_end(self.key) {
                // Its own run loop ends it next.
                return Ok((2, 0));
            }
            threads::sleep_ms(CHECK_MS);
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

fn refusal(e: SpaceError) -> Refusal {
    match e {
        SpaceError::OverLimit => Refusal::OverLimit,
        SpaceError::TooBig => Refusal::TooBig,
        _ => Refusal::NoMemory,
    }
}
