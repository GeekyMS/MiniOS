//! Random chains of requests, checked against a model of what it holds
//! (D102). Unlike `fuzz`, which makes one-off requests, this opens files,
//! starts programs, passes tickets on, drops them and uses them again, in a
//! random order, and checks every answer: a ticket it gave up must stay
//! gone, a child ticket must stay, and so on.
//!
//! Holds ticket 0: print, 1: the memory disk's file system, 2: start
//! `quiet`, 3: the memory disk itself. Its text is the seed, in decimal.
//! Exits 0, or with the number of the check that failed after printing
//! which step it was.
#![no_std]
#![no_main]

use attacks::{raw, raw5};
use minios_user::fs::{self, OPEN};
use minios_user::line::Line;
use minios_user::{
    self as sys, BAD_ADDRESS, BLOCK, Ended, MAX_MESSAGE, MAX_TEXT, NO_ROOM, NO_SUCH_TICKET,
    TIMED_OUT, TOO_BIG,
};

const SLOTS: usize = 16;
const STEPS: u32 = 4000;
/// Started programs at most, so that a run takes seconds, not minutes.
const MOST_STARTS: u32 = 40;

const WRITE: u64 = 1;
const CALL: u64 = 7;
const DROP: u64 = 10;
const READ_BLOCK: u64 = 11;
const STOP: u64 = 16;
const CHECK: u64 = 17;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Print,
    Talk,
    Start,
    Disk,
    Child,
}

struct Model {
    slots: [Option<Kind>; SLOTS],
}

impl Model {
    fn first_free(&self) -> Option<u64> {
        self.slots
            .iter()
            .position(Option::is_none)
            .map(|s| s as u64)
    }

    fn kind(&self, slot: u64) -> Option<Kind> {
        self.slots.get(slot as usize).copied().flatten()
    }
}

/// xorshift64: plenty for choosing requests, and the same seed gives the
/// same run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

minios_user::main!(main);

fn main() -> u64 {
    let mut text = [0; MAX_TEXT];
    let n = sys::text(&mut text);
    let seed = text[..n].iter().fold(0u64, |s, &d| {
        s.wrapping_mul(10)
            .wrapping_add(u64::from(d.wrapping_sub(b'0')))
    });
    let mut chains = Chains {
        model: Model {
            slots: [None; SLOTS],
        },
        random: Random(seed | 1),
        starts: 0,
        blocks: None,
        buffer: [0; MAX_MESSAGE],
        block: [0; BLOCK],
    };
    chains.model.slots[..4].copy_from_slice(&[
        Some(Kind::Print),
        Some(Kind::Talk),
        Some(Kind::Start),
        Some(Kind::Disk),
    ]);
    for step in 0..STEPS {
        if let Err(check) = chains.step() {
            let mut l = Line::new();
            l.add(b"step ");
            l.number(u64::from(step), 0);
            l.add(b" failed check ");
            l.number(check, 0);
            l.add(b"\n");
            let _ = sys::write(0, l.as_bytes());
            return check;
        }
    }
    chains.finish()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Its own memory, which it may write.
    Good,
    /// Its own code, which it may read but not write.
    Code,
    /// Not its memory at all.
    Bad,
}

struct Chains {
    model: Model,
    random: Random,
    starts: u32,
    /// How many blocks the disk has, once a read has said.
    blocks: Option<u64>,
    buffer: [u8; MAX_MESSAGE],
    block: [u8; BLOCK],
}

fn expect(ok: bool, check: u64) -> Result<(), u64> {
    if ok { Ok(()) } else { Err(check) }
}

impl Chains {
    fn slot(&mut self) -> u64 {
        // Mostly real slots, sometimes just past them or far away.
        match self.random.below(10) {
            0 => SLOTS as u64 + self.random.below(4),
            1 => self.random.next(),
            _ => self.random.below(SLOTS as u64),
        }
    }

    /// An address to hand the kernel, and what it is.
    fn address(&mut self) -> (u64, Place) {
        let good = self.buffer.as_mut_ptr().expose_provenance() as u64;
        match self.random.below(6) {
            0 => (0, Place::Bad),
            1 => (0xffff_ff80_0008_0000, Place::Bad),
            2 => ((main as fn() -> u64) as usize as u64, Place::Code),
            3 => (self.random.next() | 1 << 63, Place::Bad),
            _ => (good, Place::Good),
        }
    }

    fn step(&mut self) -> Result<(), u64> {
        match self.random.below(9) {
            0 => self.drop_one(),
            1 => self.open(),
            2 => self.start(),
            3 => self.wait_or_check(),
            4 => self.stop(),
            5 => self.read_block(),
            6 => self.print(),
            7 => self.wrong_kind(),
            _ => self.anything(),
        }
    }

    fn drop_one(&mut self) -> Result<(), u64> {
        let slot = self.slot();
        // Gives up one of its first four only now and then, so that the run
        // keeps something to work with.
        if slot < 4 && self.random.below(20) != 0 {
            return Ok(());
        }
        let answer = raw(DROP, slot, 0, 0, 0);
        match self.model.kind(slot) {
            Some(Kind::Child) => expect(answer == Err(NO_SUCH_TICKET), 10),
            Some(_) => {
                expect(answer.is_ok(), 11)?;
                self.model.slots[slot as usize] = None;
                // Gone: using it again is refused.
                expect(raw(DROP, slot, 0, 0, 0) == Err(NO_SUCH_TICKET), 12)
            }
            None => expect(answer == Err(NO_SUCH_TICKET), 13),
        }
    }

    /// Opens a file through a talk ticket, sometimes with a time limit too
    /// short for the answer.
    fn open(&mut self) -> Result<(), u64> {
        let slot = self.slot();
        let ms = [0, 1, 5, 50, 2_000][self.random.below(5) as usize];
        let path = b"HELLO.TXT";
        self.buffer[0] = OPEN;
        self.buffer[1..1 + path.len()].copy_from_slice(path);
        let free = self.model.first_free();
        let answer = sys::call(slot, &mut self.buffer, 1 + path.len(), ms);
        match (self.model.kind(slot), answer) {
            (Some(Kind::Talk), Ok((_, Some(given)))) => {
                expect(self.buffer[0] == fs::OK, 20)?;
                expect(Some(given) == free, 21)?;
                self.model.slots[given as usize] = Some(Kind::Talk);
                Ok(())
            }
            // A file ticket is a talk ticket too, but opening through it
            // is refused by the file system, with no new ticket.
            (Some(Kind::Talk), Ok((_, None))) => expect(self.buffer[0] != fs::OK, 22),
            (Some(Kind::Talk), Err(TIMED_OUT)) => expect(ms < 2_000, 23),
            (Some(Kind::Talk), Err(NO_ROOM)) => expect(free.is_none(), 24),
            (Some(Kind::Talk), Err(_)) => Err(25),
            (_, answer) => expect(answer == Err(NO_SUCH_TICKET), 26),
        }
    }

    fn start(&mut self) -> Result<(), u64> {
        if self.starts >= MOST_STARTS {
            return Ok(());
        }
        let slot = self.slot();
        let chosen = match self.random.below(4) {
            0 => 0,
            1 => 1,
            2 => self.random.below(1 << SLOTS),
            _ => self.random.next(),
        };
        let limit = [0, 16 << 10, 32 << 10, 1 << 40][self.random.below(4) as usize];
        let answer = sys::start(slot, limit, chosen);
        if self.model.kind(slot) != Some(Kind::Start) {
            return expect(answer == Err(NO_SUCH_TICKET), 30);
        }
        // What the kernel must refuse to pass on: anything it does not
        // hold, and child tickets.
        let passable = (0..SLOTS).all(|s| {
            chosen & (1 << s) == 0 || matches!(self.model.slots[s], Some(k) if k != Kind::Child)
        }) && chosen >> SLOTS == 0;
        let free = self.model.first_free();
        match answer {
            Ok(child) => {
                expect(passable && Some(child) == free, 31)?;
                self.model.slots[child as usize] = Some(Kind::Child);
                self.starts += 1;
                Ok(())
            }
            Err(NO_SUCH_TICKET) => expect(!passable, 32),
            Err(NO_ROOM) => expect(passable && free.is_none(), 33),
            // Not enough memory to lend, or none left: both fine.
            Err(_) => expect(passable, 34),
        }
    }

    fn wait_or_check(&mut self) -> Result<(), u64> {
        let slot = self.slot();
        let blocking = self.random.below(2) == 0;
        let child = self.model.kind(slot) == Some(Kind::Child);
        if blocking {
            let answer = sys::wait(slot);
            if !child {
                return expect(answer == Err(NO_SUCH_TICKET), 40);
            }
            expect(answer.is_ok(), 41)?;
            self.model.slots[slot as usize] = None;
            // Its ticket is gone: a second wait is refused.
            expect(sys::wait(slot) == Err(NO_SUCH_TICKET), 42)
        } else {
            let answer = raw(CHECK, slot, 0, 0, 0);
            if !child {
                return expect(answer == Err(NO_SUCH_TICKET), 43);
            }
            match answer {
                Ok((3, _)) => Ok(()),
                Ok(_) => {
                    self.model.slots[slot as usize] = None;
                    Ok(())
                }
                Err(_) => Err(44),
            }
        }
    }

    fn stop(&mut self) -> Result<(), u64> {
        let slot = self.slot();
        let answer = raw(STOP, slot, 0, 0, 0);
        match self.model.kind(slot) {
            Some(Kind::Child) => expect(answer.is_ok(), 50),
            _ => expect(answer == Err(NO_SUCH_TICKET), 51),
        }
    }

    fn read_block(&mut self) -> Result<(), u64> {
        let slot = self.slot();
        let block = match self.random.below(3) {
            0 => self.random.below(64),
            1 => self.random.below(1 << 20),
            _ => self.random.next(),
        };
        let good = self.block.as_mut_ptr().expose_provenance() as u64;
        let (address, place) = match self.random.below(4) {
            0 => self.address(),
            _ => (good, Place::Good),
        };
        let answer = raw(READ_BLOCK, slot, block, address, 0);
        match self.model.kind(slot) {
            // The kernel writes only where the program could (code is not).
            Some(Kind::Disk) if place != Place::Good => expect(answer == Err(BAD_ADDRESS), 60),
            Some(Kind::Disk) => match (answer, self.blocks) {
                (Ok((0, count)), known) => {
                    expect(block < count && known.is_none_or(|k| k == count), 61)?;
                    self.blocks = Some(count);
                    Ok(())
                }
                (Err(TOO_BIG), Some(count)) => expect(block >= count, 62),
                (Err(TOO_BIG), None) => Ok(()),
                _ => Err(63),
            },
            _ => expect(answer == Err(NO_SUCH_TICKET), 64),
        }
    }

    fn print(&mut self) -> Result<(), u64> {
        let slot = self.slot();
        let (address, place) = self.address();
        let length = 1 + self.random.below(48);
        // Writing answers once: only x0 counts.
        let answer = raw(WRITE, slot, address, length, 0).map(|(n, _)| n);
        match self.model.kind(slot) {
            // The kernel may read its code, as the program itself can.
            Some(Kind::Print) if place != Place::Bad => expect(answer == Ok(length), 70),
            Some(Kind::Print) => expect(answer == Err(BAD_ADDRESS), 71),
            _ => expect(answer == Err(NO_SUCH_TICKET), 72),
        }
    }

    /// A ticket of one kind used for a request that needs another.
    fn wrong_kind(&mut self) -> Result<(), u64> {
        let slot = self.slot();
        let (address, _) = self.address();
        let (number, needs) = match self.random.below(4) {
            0 => (WRITE, Kind::Print),
            1 => (CALL, Kind::Talk),
            2 => (READ_BLOCK, Kind::Disk),
            _ => (STOP, Kind::Child),
        };
        if self.model.kind(slot) == Some(needs) {
            return Ok(());
        }
        let answer = raw5(number, [slot, address, 1, 16, 10]);
        expect(answer == Err(NO_SUCH_TICKET), 80)
    }

    /// Any request with random arguments, except those that change its
    /// tickets (the model would lose track) or end it.
    fn anything(&mut self) -> Result<(), u64> {
        let numbers = [1, 2, 3, 4, 8, 9, 11, 13, 14, 15, 18, 19, 99];
        let number = numbers[self.random.below(numbers.len() as u64) as usize];
        let mut args = [0; 5];
        for a in &mut args {
            *a = match self.random.below(4) {
                0 => self.random.below(SLOTS as u64),
                1 => self.address().0,
                2 => self.random.below(2048),
                _ => self.random.next(),
            };
        }
        match number {
            // A short sleep, and a little memory.
            3 => args[0] %= 5,
            4 => args[0] %= 3,
            // Printing is paced (D107); keep it short.
            1 => args[2] %= 64,
            _ => {}
        }
        let _ = raw5(number, args);
        Ok(())
    }

    /// Waits for every program it started, and checks that the file system
    /// still answers.
    fn finish(&mut self) -> u64 {
        for slot in 0..SLOTS as u64 {
            if self.model.kind(slot) == Some(Kind::Child) {
                match sys::wait(slot) {
                    Ok(Ended::Exited(_) | Ended::Stopped | Ended::Failed) => {}
                    Err(_) => return 90,
                }
            }
        }
        for slot in 0..SLOTS as u64 {
            if self.model.kind(slot) == Some(Kind::Talk) {
                let path = b"HELLO.TXT";
                self.buffer[0] = OPEN;
                self.buffer[1..1 + path.len()].copy_from_slice(path);
                // A file ticket refuses OPEN; a folder ticket answers.
                return match sys::call(slot, &mut self.buffer, 1 + path.len(), 5_000) {
                    Ok(_) => 0,
                    Err(_) => 91,
                };
            }
        }
        0
    }
}
