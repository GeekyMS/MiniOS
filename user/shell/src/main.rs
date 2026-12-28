//! The shell (B7). Reads what is typed through the keyboard ticket, which
//! only it holds (D94), and starts each command with tickets for exactly
//! what the line names (D95). Ctrl-C stops the running command (D98).
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

mod line;

use line::{Commands, Disk, Editor, Key, Kind, Line, Plan, Problem, chosen, plan};
use minios_user::fs::{self, BAD_PATH, BROKEN_DISK, NOT_A_FOLDER, NOT_FOUND};
use minios_user::line::Line as Text;
use minios_user::{self as sys, FOREVER, MAX_TEXT, NO_SERVER, NO_SUCH_TICKET, TIMED_OUT};

/// Its tickets, as the kernel hands them over. Its commands' start
/// tickets come next, then the memory disk, then the SD card if there is
/// one.
const PRINT: u64 = 0;
const KEYBOARD: u64 = 1;
const PROGRAMS: u64 = 2;
const FIRST_COMMAND: u64 = 3;

/// What each command may use.
const COMMAND_LIMIT: u64 = 128 << 10;
/// How often it looks for Ctrl-C while a command runs.
const CHECK_MS: u64 = 20;
const PROMPT: &[u8] = b"minios> ";
const CTRL_C: u8 = 0x03;

minios_user::main!(main);

fn out(text: &[u8]) {
    let _ = sys::show(KEYBOARD, text);
}

/// Keys read but not used yet: typed ahead of the prompt.
struct Keys {
    bytes: [u8; 64],
    at: usize,
    count: usize,
}

impl Keys {
    fn next(&mut self) -> Option<u8> {
        while self.at >= self.count {
            self.count = sys::read_keys(KEYBOARD, &mut self.bytes, FOREVER).ok()?;
            self.at = 0;
        }
        let b = self.bytes[self.at];
        self.bytes[self.at] = 0;
        self.at += 1;
        Some(b)
    }
}

fn main() -> u64 {
    let mut text = [0; MAX_TEXT];
    let n = sys::text(&mut text);
    let commands = Commands::parse(&text[..n]);
    let memory = FIRST_COMMAND + commands.count() as u64;
    let card = memory + 1;
    out(b"MiniOS shell. Type help to see the commands.\n");
    let mut editor = Editor::new();
    let mut keys = Keys {
        bytes: [0; 64],
        at: 0,
        count: 0,
    };
    out(PROMPT);
    loop {
        // Without the keyboard it has nothing to do.
        let Some(byte) = keys.next() else {
            return 1;
        };
        match editor.key(byte) {
            Key::Nothing => {}
            Key::Show(b) => out(&[b]),
            Key::Erase => out(b"\x08 \x08"),
            Key::Cancel => {
                out(b"^C\n");
                out(PROMPT);
            }
            Key::Enter => {
                out(b"\n");
                match plan(&commands, editor.line()) {
                    Ok(Line::Empty) => {}
                    Ok(Line::Help) => help(&commands),
                    Ok(Line::Run(p)) => run(&p, memory, card),
                    Err(problem) => explain(problem),
                }
                editor.clear();
                out(PROMPT);
            }
        }
    }
}

fn help(commands: &Commands) {
    out(b"commands:\n");
    for (name, kind) in commands.iter() {
        let (argument, what): (&[u8], &[u8]) = match kind {
            Kind::Folder => (b" disk:folder", b"list a folder"),
            Kind::File => (b" disk:file", b"show a file"),
            Kind::Programs => (b"", b"list the running programs"),
            Kind::Text => (b" text", b"show the text"),
        };
        let mut t = Text::new();
        t.add(b"  ")
            .add(name)
            .add(argument)
            .pad(22)
            .add(what)
            .add(b"\n");
        out(t.as_bytes());
    }
    let mut t = Text::new();
    t.add(b"  help").pad(22).add(b"this list\n");
    out(t.as_bytes());
    out(b"disks: mem: the memory disk, card: the SD card. Ctrl-C stops a command.\n");
}

fn explain(problem: Problem) {
    let mut t = Text::new();
    match problem {
        Problem::Unknown(name) => t.add(b"unknown command: ").add(name).add(b" (try help)"),
        Problem::NeedsPath => t.add(b"name a folder or file, such as mem:DOCS"),
        Problem::TooMany => t.add(b"name one folder or file"),
        Problem::NoDisk => t.add(b"say which disk: mem: or card:"),
        Problem::BadDisk(disk) => t.add(b"no disk called ").add(disk),
    };
    t.add(b"\n");
    out(t.as_bytes());
}

fn run(p: &Plan, memory: u64, card: u64) {
    let mut opened = None;
    let mut ours = None;
    if let Some((disk, path)) = p.target {
        let disk = match disk {
            Disk::Memory => memory,
            Disk::Card => card,
        };
        match open(disk, path, p.kind) {
            Ok((ticket, new)) => {
                opened = Some(ticket);
                ours = new.then_some(ticket);
            }
            Err(why) => {
                let mut t = Text::new();
                t.add(p.name).add(b": ").add(why).add(b"\n");
                out(t.as_bytes());
                return;
            }
        }
    }
    let ticket = FIRST_COMMAND + p.command as u64;
    let started = match chosen(p.kind, PRINT, opened, PROGRAMS) {
        Some(mask) => sys::start_with(ticket, COMMAND_LIMIT, mask, p.text),
        None => Err(NO_SUCH_TICKET),
    };
    match started {
        Ok(child) => watch(child),
        Err(_) => {
            let mut t = Text::new();
            t.add(p.name).add(b": could not be started\n");
            out(t.as_bytes());
        }
    }
    // The command had its own copy; the shell keeps only the disks.
    if let Some(ticket) = ours {
        let _ = sys::drop_ticket(ticket);
    }
}

/// Opens what the line names. Answers the ticket, and whether it is a new
/// one, rather than the disk's own.
fn open(disk: u64, path: &[u8], kind: Kind) -> Result<(u64, bool), &'static [u8]> {
    if path.is_empty() {
        if kind != Kind::Folder {
            return Err(b"that is a whole disk, not a file");
        }
        // The whole disk, as named. Asked once first, so that a missing
        // disk is reported like any other.
        return match fs::list(disk, 0, &mut [0; 12]) {
            Ok(_) => Ok((disk, false)),
            Err(e) => Err(why(e)),
        };
    }
    let (ticket, found) = fs::open(disk, path).map_err(why)?;
    let wrong: Option<&[u8]> = match kind {
        Kind::Folder if !found.folder => Some(b"not a folder"),
        Kind::File if found.folder => Some(b"that is a folder, not a file"),
        _ => None,
    };
    if let Some(wrong) = wrong {
        let _ = sys::drop_ticket(ticket);
        return Err(wrong);
    }
    Ok((ticket, true))
}

fn why(e: fs::Error) -> &'static [u8] {
    match e {
        fs::Error::Fs(NOT_FOUND | NOT_A_FOLDER) => b"not found",
        fs::Error::Fs(BAD_PATH) => b"not a valid path",
        fs::Error::Fs(BROKEN_DISK) => b"the disk is damaged",
        fs::Error::Kernel(NO_SUCH_TICKET) => b"no such disk here",
        fs::Error::Kernel(NO_SERVER) => b"that disk's file system has ended",
        fs::Error::Kernel(TIMED_OUT) => b"that disk's file system did not answer in time",
        _ => b"cannot open it",
    }
}

/// Waits for a command, stopping it on Ctrl-C (D98). Other keys typed
/// meanwhile are dropped: they were not meant for the next line.
fn watch(child: u64) {
    let mut keys = [0; 64];
    loop {
        match sys::check(child) {
            Ok(None) => {}
            Ok(Some(_)) | Err(_) => return,
        }
        let n = sys::read_keys(KEYBOARD, &mut keys, CHECK_MS).unwrap_or(0);
        if keys[..n].contains(&CTRL_C) {
            out(b"^C\n");
            let _ = sys::stop(child);
        }
        keys.fill(0);
    }
}
