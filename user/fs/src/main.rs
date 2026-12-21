//! The file system program (D33, D80 to D88). It reads a FAT32 disk through
//! its disk ticket and answers through its serve ticket. Runs at EL0 like
//! any program: a bug here, or a booby-trapped disk, can only crash it.
//!
//! It keeps no list of who opened what. Every ticket it hands out carries a
//! number saying which folder or file it is for, and the kernel stamps that
//! number on every message (D81, D88), so programs can neither forge nor
//! change it.
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use minios_fat::{Disk, Entry, Error, SECTOR, Volume};
use minios_user::fs::{
    BAD_PATH, BAD_REQUEST, BROKEN_DISK, LIST, MAX_READ, NOT_A_FILE, NOT_A_FOLDER, NOT_FOUND, OK,
    OPEN, READ,
};
use minios_user::{self as sys, BLOCK, MAX_MESSAGE};

/// Its tickets, as the kernel hands them over.
const SERVE: u64 = 0;
const DISK: u64 = 1;

minios_user::main!(main);

struct Blocks {
    count: u64,
}

impl Disk for Blocks {
    fn read(&mut self, sector: u32, out: &mut [u8; SECTOR]) -> Result<(), Error> {
        if u64::from(sector) >= self.count {
            return Err(Error::Disk);
        }
        let out: &mut [u8; BLOCK] = out;
        sys::read_block(DISK, u64::from(sector), out).map_err(|_| Error::Disk)?;
        Ok(())
    }
}

fn main() -> u64 {
    let Ok(count) = sys::read_block(DISK, 0, &mut [0; BLOCK]) else {
        return 1;
    };
    let mut disk = Blocks { count };
    let sectors = u32::try_from(count).unwrap_or(u32::MAX);
    let Ok(volume) = Volume::open(&mut disk, sectors) else {
        return 2;
    };
    let mut message = [0; MAX_MESSAGE];
    loop {
        let Ok((length, badge)) = sys::receive(SERVE, &mut message) else {
            // Without its serve ticket it has nothing to do.
            return 3;
        };
        let (answer, give) = serve(&volume, &mut disk, badge, &mut message, length);
        let _ = sys::reply(SERVE, &message[..answer], give);
    }
}

// What a ticket's number means (D88). 0 is the whole disk, as the kernel
// hands it out. Otherwise: bits 60 and 61 the kind, 28 to 59 a file's size,
// 0 to 27 where it starts.
const FOLDER: u64 = 1 << 60;
const FILE: u64 = 2 << 60;
const CLUSTER: u64 = (1 << 28) - 1;

fn entry_of(volume: &Volume, badge: u64) -> Option<Entry> {
    let cluster = (badge & CLUSTER) as u32;
    let size = ((badge >> 28) & 0xFFFF_FFFF) as u32;
    match badge & (3 << 60) {
        _ if badge == 0 => Some(volume.root()),
        FOLDER => Some(Entry::known(true, cluster, 0)),
        FILE => Some(Entry::known(false, cluster, size)),
        _ => None,
    }
}

fn badge_of(entry: &Entry) -> u64 {
    let cluster = u64::from(entry.cluster) & CLUSTER;
    if entry.folder {
        FOLDER | cluster
    } else {
        FILE | u64::from(entry.size) << 28 | cluster
    }
}

fn status(e: Error) -> u8 {
    match e {
        Error::NotFound => NOT_FOUND,
        Error::BadPath => BAD_PATH,
        Error::NotAFolder => NOT_A_FOLDER,
        Error::NotAFile => NOT_A_FILE,
        Error::Disk | Error::NotFat32 | Error::Corrupt => BROKEN_DISK,
    }
}

fn u32_at(m: &[u8], at: usize) -> Option<u32> {
    let b = m.get(at..at + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Answers one message in place. Returns the answer's length and the
/// ticket to hand over, if any.
fn serve(
    volume: &Volume,
    disk: &mut Blocks,
    badge: u64,
    m: &mut [u8; MAX_MESSAGE],
    length: usize,
) -> (usize, Option<u64>) {
    let fail = |m: &mut [u8; MAX_MESSAGE], s: u8| {
        m[0] = s;
        (1, None)
    };
    let Some(here) = entry_of(volume, badge) else {
        return fail(m, BAD_REQUEST);
    };
    let length = length.min(MAX_MESSAGE);
    match m[0] {
        _ if length == 0 => fail(m, BAD_REQUEST),
        OPEN => {
            let mut path = [0; MAX_MESSAGE];
            let path = &mut path[..length - 1];
            path.copy_from_slice(&m[1..length]);
            match volume.find(disk, &here, path) {
                // A start the ticket's number cannot hold: only a broken
                // disk says that, and it must not turn into another file.
                Ok(found) if u64::from(found.cluster) > CLUSTER => fail(m, BROKEN_DISK),
                Ok(found) => {
                    write_found(m, &found);
                    (6, Some(badge_of(&found)))
                }
                Err(e) => fail(m, status(e)),
            }
        }
        READ => {
            // Only what arrived: the rest of the buffer is an older message.
            let sent = &m[..length];
            let (Some(place), Some(count)) = (u32_at(sent, 1), sent.get(5..7)) else {
                return fail(m, BAD_REQUEST);
            };
            let count = usize::from(u16::from_le_bytes([count[0], count[1]])).min(MAX_READ);
            match volume.read(disk, &here, place, &mut m[1..1 + count]) {
                Ok(n) => {
                    m[0] = OK;
                    (1 + n, None)
                }
                Err(e) => fail(m, status(e)),
            }
        }
        LIST => {
            let Some(index) = u32_at(&m[..length], 1) else {
                return fail(m, BAD_REQUEST);
            };
            match volume.entry_at(disk, &here, index) {
                Ok(Some(found)) => {
                    write_found(m, &found);
                    let name = found.name();
                    m[6..6 + name.len()].copy_from_slice(name);
                    (6 + name.len(), None)
                }
                Ok(None) => fail(m, NOT_FOUND),
                Err(e) => fail(m, status(e)),
            }
        }
        _ => fail(m, BAD_REQUEST),
    }
}

fn write_found(m: &mut [u8; MAX_MESSAGE], found: &Entry) {
    m[0] = OK;
    m[1] = u8::from(found.folder);
    m[2..6].copy_from_slice(&found.size.to_le_bytes());
}
