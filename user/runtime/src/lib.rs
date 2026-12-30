//! What every MiniOS program written in Rust starts from: where it starts
//! running, its requests to the kernel, and what happens if it panics.
//!
//! This is the only place a program needs `unsafe` (D88): the instruction
//! that asks the kernel for something. Everything else is safe wrappers, so
//! programs themselves can forbid `unsafe`.
#![no_std]

pub mod fs;
pub mod line;

/// The longest message between programs, each way (D88).
pub const MAX_MESSAGE: usize = 1024;
/// The size of a disk block.
pub const BLOCK: usize = 512;

// Request numbers, as the kernel decodes them.
const EXIT: u64 = 0;
const WRITE: u64 = 1;
const SLEEP: u64 = 3;
const START: u64 = 5;
const WAIT: u64 = 6;
const CALL: u64 = 7;
const RECEIVE: u64 = 8;
const REPLY: u64 = 9;
const DROP: u64 = 10;
const READ_BLOCK: u64 = 11;
const START_WITH: u64 = 12;
const TEXT: u64 = 13;
const READ_KEYS: u64 = 14;
const SHOW: u64 = 15;
const STOP: u64 = 16;
const CHECK: u64 = 17;
const LIST_PROGRAMS: u64 = 18;

/// The longest text line a program can be started with (D100).
pub const MAX_TEXT: usize = 256;
/// The longest description of one program in the list (D97).
pub const MAX_ENTRY: usize = 64;
/// Waits for ever, for `read_keys` and `call`.
pub const FOREVER: u64 = u64::MAX;

/// What `reply` passes when it hands over no ticket.
const NO_TICKET: u64 = u64::MAX;

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".section .text._start",
    ".global _start",
    "_start:",
    "bl {start}",
    "minios_request:",
    ".global minios_request",
    // Arguments in x0 to x4, the request's number in x5.
    "mov x8, x5",
    "svc #0",
    "ret",
    start = sym begin,
);

// On a PC (D120): a software interrupt, with the number in rax. The
// arguments are already where the kernel wants them (rdi, rsi, rdx, rcx,
// r8), and the answer comes back in rax and rdx, as a pair is returned.
#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".section .text._start",
    ".global _start",
    "_start:",
    "call {start}",
    "minios_request:",
    ".global minios_request",
    "mov rax, r9",
    "int 0x80",
    "ret",
    start = sym begin,
);

#[repr(C)]
struct Answer {
    first: u64,
    second: u64,
}

unsafe extern "C" {
    /// SAFETY, for callers: any address passed must be valid for what the
    /// request does with it, as each wrapper below makes sure.
    fn minios_request(a: u64, b: u64, c: u64, d: u64, e: u64, number: u64) -> Answer;
}

/// Why the kernel refused a request: its refusal number (D67).
pub type Refusal = u64;

pub const BAD_ADDRESS: Refusal = 2;
pub const TOO_BIG: Refusal = 3;
pub const NO_SUCH_TICKET: Refusal = 6;
pub const NO_ROOM: Refusal = 7;
pub const NO_SERVER: Refusal = 8;
pub const NO_CALLER: Refusal = 9;
pub const DISK_FAILED: Refusal = 10;
pub const TIMED_OUT: Refusal = 11;

fn request(number: u64, a: u64, b: u64, c: u64, d: u64) -> Result<(u64, u64), Refusal> {
    request5(number, [a, b, c, d, 0])
}

fn request5(number: u64, arguments: [u64; 5]) -> Result<(u64, u64), Refusal> {
    let [a, b, c, d, e] = arguments;
    // SAFETY: this request names no memory, or the caller checked it.
    let answer = unsafe { minios_request(a, b, c, d, e, number) };
    if (answer.first as i64) < 0 {
        Err(answer.first.wrapping_neg())
    } else {
        Ok((answer.first, answer.second))
    }
}

fn address(bytes: &[u8]) -> u64 {
    bytes.as_ptr().expose_provenance() as u64
}

fn address_mut(bytes: &mut [u8]) -> u64 {
    bytes.as_mut_ptr().expose_provenance() as u64
}

unsafe extern "Rust" {
    /// Defined by `main!` in the program.
    fn minios_main() -> u64;
}

extern "C" fn begin() -> ! {
    // SAFETY: `main!` defines it, with this signature.
    let code = unsafe { minios_main() };
    exit(code)
}

/// Names the program's main function, which returns its exit code.
#[macro_export]
macro_rules! main {
    ($main:path) => {
        #[unsafe(export_name = "minios_main")]
        fn __minios_main() -> u64 {
            $main()
        }
    };
}

pub fn exit(code: u64) -> ! {
    let _ = request(EXIT, code, 0, 0, 0);
    loop {
        core::hint::spin_loop();
    }
}

/// Shows text, if `ticket` is a print ticket.
pub fn write(ticket: u64, text: &[u8]) -> Result<(), Refusal> {
    for chunk in text.chunks(1024) {
        request(WRITE, ticket, address(chunk), chunk.len() as u64, 0)?;
    }
    Ok(())
}

pub fn sleep(ms: u64) {
    let _ = request(SLEEP, ms, 0, 0, 0);
}

/// Starts the program a start ticket names, lending it `limit` bytes and
/// the tickets whose numbers are set in `chosen`. Answers its ticket.
pub fn start(ticket: u64, limit: u64, chosen: u64) -> Result<u64, Refusal> {
    request(START, ticket, limit, chosen, 0).map(|(t, _)| t)
}

/// How a started program ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Exited(u64),
    Failed,
    Stopped,
}

pub fn wait(ticket: u64) -> Result<Ended, Refusal> {
    let (how, code) = request(WAIT, ticket, 0, 0, 0)?;
    Ok(ended(how, code))
}

fn ended(how: u64, code: u64) -> Ended {
    match how {
        0 => Ended::Exited(code),
        1 => Ended::Failed,
        _ => Ended::Stopped,
    }
}

/// Like `start`, also handing the program `text` (at most `MAX_TEXT`
/// bytes, D100).
pub fn start_with(ticket: u64, limit: u64, chosen: u64, text: &[u8]) -> Result<u64, Refusal> {
    let text = text.get(..MAX_TEXT).unwrap_or(text);
    let packed = (text.len() as u64) << 48 | address(text);
    request(START_WITH, ticket, limit, chosen, packed).map(|(t, _)| t)
}

/// The text this program was started with. Returns its length.
pub fn text(out: &mut [u8; MAX_TEXT]) -> usize {
    request(TEXT, address_mut(out), MAX_TEXT as u64, 0, 0).map_or(0, |(n, _)| n as usize)
}

/// Typed keys, through the keyboard ticket, waiting at most `ms` for the
/// first (D94). Returns how many; 0 if none came in time.
pub fn read_keys(ticket: u64, out: &mut [u8], ms: u64) -> Result<usize, Refusal> {
    request(READ_KEYS, ticket, address_mut(out), out.len() as u64, ms).map(|(n, _)| n as usize)
}

/// Shows text untagged, through the keyboard ticket (D94).
pub fn show(ticket: u64, text: &[u8]) -> Result<(), Refusal> {
    for chunk in text.chunks(1024) {
        request(SHOW, ticket, address(chunk), chunk.len() as u64, 0)?;
    }
    Ok(())
}

/// Stops a program this one started (D98). `wait` or `check` then says it
/// was stopped.
pub fn stop(ticket: u64) -> Result<(), Refusal> {
    request(STOP, ticket, 0, 0, 0).map(|_| ())
}

/// How a started program ended, or `None` if it is still running.
pub fn check(ticket: u64) -> Result<Option<Ended>, Refusal> {
    let (how, code) = request(CHECK, ticket, 0, 0, 0)?;
    Ok((how != 3).then(|| ended(how, code)))
}

/// One running program, as the program list describes it (D97).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Program {
    pub number: u32,
    pub ending: bool,
    pub limit_kb: u32,
    pub cpu_ms: u32,
    name: [u8; MAX_ENTRY],
    name_length: usize,
}

impl Program {
    pub fn name(&self) -> &[u8] {
        self.name.get(..self.name_length).unwrap_or(&[])
    }
}

/// The running program at `index`, through a program list ticket, or
/// `None` past the last.
pub fn list_programs(ticket: u64, index: u64) -> Result<Option<Program>, Refusal> {
    let mut entry = [0; MAX_ENTRY];
    let (n, _) = request(
        LIST_PROGRAMS,
        ticket,
        index,
        address_mut(&mut entry),
        MAX_ENTRY as u64,
    )?;
    let entry = entry.get(..n as usize).unwrap_or(&[]);
    if entry.is_empty() {
        return Ok(None);
    }
    let word = |at: usize| -> Option<u32> {
        let b = entry.get(at..at + 4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let (Some(number), Some(&ending), Some(limit_kb), Some(cpu_ms), Some(name)) =
        (word(0), entry.get(4), word(5), word(9), entry.get(13..))
    else {
        return Ok(None);
    };
    let mut program = Program {
        number,
        ending: ending != 0,
        limit_kb,
        cpu_ms,
        name: [0; MAX_ENTRY],
        name_length: name.len(),
    };
    program.name[..name.len()].copy_from_slice(name);
    Ok(Some(program))
}

/// Sends the first `length` bytes of `message` through a talk ticket and
/// waits up to `ms` (`FOREVER` for no limit) for the answer (D106). The
/// answer replaces the message; returns its length, and the number of the
/// ticket that came with it, if any (D87).
pub fn call(
    ticket: u64,
    message: &mut [u8],
    length: usize,
    ms: u64,
) -> Result<(usize, Option<u64>), Refusal> {
    let length = length.min(message.len());
    let (got, given) = request5(
        CALL,
        [
            ticket,
            address_mut(message),
            length as u64,
            message.len() as u64,
            ms,
        ],
    )?;
    Ok((got as usize, (given != NO_TICKET).then_some(given)))
}

/// Waits for a message through a serve ticket. Returns its length and the
/// number stamped on the ticket it came through (D81).
pub fn receive(ticket: u64, buffer: &mut [u8]) -> Result<(usize, u64), Refusal> {
    let (length, badge) = request(RECEIVE, ticket, address_mut(buffer), buffer.len() as u64, 0)?;
    Ok((length as usize, badge))
}

/// Answers the last message received, handing over a new ticket stamped
/// `give` if there is one (D87).
pub fn reply(ticket: u64, message: &[u8], give: Option<u64>) -> Result<(), Refusal> {
    let give = give.unwrap_or(NO_TICKET);
    request(REPLY, ticket, address(message), message.len() as u64, give).map(|_| ())
}

/// Gives up a ticket, freeing its place in the list.
pub fn drop_ticket(ticket: u64) -> Result<(), Refusal> {
    request(DROP, ticket, 0, 0, 0).map(|_| ())
}

/// Reads one block of the disk a disk ticket names. Returns how many
/// blocks the disk has.
pub fn read_block(ticket: u64, block: u64, out: &mut [u8; BLOCK]) -> Result<u64, Refusal> {
    request(READ_BLOCK, ticket, block, address_mut(out), 0).map(|(_, blocks)| blocks)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    exit(254)
}
