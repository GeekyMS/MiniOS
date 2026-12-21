//! Programs: code the kernel does not trust, running at EL0 in their own
//! memory. Each has a kernel thread that runs it and serves its requests.
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use core::sync::atomic::{AtomicUsize, Ordering};

use minios_core::manager::ManagerError;
use minios_core::process::ProcId;
use minios_core::process_table::MAX_NAME_BYTES;

use crate::arch::lock::Lock;
use crate::arch::{self, Context, Stopped};
use crate::console::println;
use crate::requests::{self, MAX_WRITE, Refusal, Request};
use crate::space::{Space, SpaceError};
use crate::threads;

/// Release builds say only why a program ended, not where (D52).
const DETAILED: bool = cfg!(debug_assertions) && !cfg!(feature = "test-release-report");

struct Program {
    name: String,
    space: Space,
    context: Context,
}

/// Programs that are ready but whose thread has not picked them up yet.
static WAITING: Lock<Vec<(usize, Program)>> = Lock::new(Vec::new());
static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Where a new program's memory went. Only tests look.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct Started {
    pub id: ProcId,
    pub code: usize,
    pub stack_top: usize,
    pub extra: usize,
}

/// Only shown in reports.
#[allow(dead_code)]
#[derive(Debug)]
pub enum StartError {
    NameTooLong,
    Memory(SpaceError),
    Thread(ManagerError),
}

/// Starts a program with this code, allowed `limit` bytes of memory in all
/// (D69). Anything missing is refused, never a crash (D57).
pub fn start(name: &str, code: &[u8], limit: usize) -> Result<Started, StartError> {
    if name.len() > MAX_NAME_BYTES {
        return Err(StartError::NameTooLong);
    }
    let mut own_name = String::new();
    own_name
        .try_reserve(name.len())
        .map_err(|_| StartError::Memory(SpaceError::NoMemory))?;
    own_name.push_str(name);

    let space = Space::new(code, limit).map_err(StartError::Memory)?;
    let layout = *space.layout();
    let context = Context::new(layout.code, layout.stack_top, space.register());
    let key = NEXT.fetch_add(1, Ordering::Relaxed);
    let program = Program {
        name: own_name,
        space,
        context,
    };
    WAITING.with(|w| {
        w.try_reserve(1)
            .map_err(|_| StartError::Memory(SpaceError::NoMemory))?;
        w.push((key, program));
        Ok(())
    })?;
    match threads::spawn(name, 0, run, key) {
        Ok(id) => Ok(Started {
            id,
            code: layout.code,
            stack_top: layout.stack_top,
            extra: layout.extra,
        }),
        Err(e) => {
            drop(take(key));
            Err(StartError::Thread(e))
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
    println!("program {} ended: {ending}", program.name);
    // Dropping it gives back all its memory, wiped (D58).
}

enum Ending {
    Exited(u64),
    Failed {
        why: &'static str,
        pc: u64,
        address: u64,
    },
}

impl fmt::Display for Ending {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Ending::Exited(code) => write!(f, "exited with code {code}"),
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
            let answer = match requests::decode(x[8], [x[0], x[1]]) {
                Ok(Request::Exit(code)) => return Ending::Exited(code),
                Ok(request) => self.serve(request),
                Err(refusal) => refusal.answer(),
            };
            self.context.x[0] = answer;
        }
    }

    fn serve(&mut self, request: Request) -> u64 {
        let answer = match request {
            Request::Exit(_) => Ok(0),
            Request::Write { address, length } => self.write(address, length as usize),
            Request::GiveWay => {
                threads::give_way();
                Ok(0)
            }
            Request::Sleep { ms } => {
                threads::sleep_ms(ms);
                Ok(0)
            }
            Request::Grow { pages } => match self.space.grow(pages as usize) {
                Ok(address) => Ok(address as u64),
                Err(SpaceError::OverLimit) => Err(Refusal::OverLimit),
                Err(SpaceError::TooBig) => Err(Refusal::TooBig),
                Err(_) => Err(Refusal::NoMemory),
            },
        };
        answer.unwrap_or_else(Refusal::answer)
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
