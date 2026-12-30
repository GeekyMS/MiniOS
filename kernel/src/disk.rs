//! The disks programs can read, a block at a time, through a disk ticket
//! (D84, D89): the memory disk built into the kernel, and the data section
//! of the SD card (D90). Block numbers on the card count from the start of
//! that section, so nothing else on the card can be named. A PC has no card
//! reader we drive; its own disk comes in B9c (D113).
use core::fmt;

use crate::arch::lock::Lock;
#[cfg(target_arch = "aarch64")]
use crate::arch::timer::now_us;
#[cfg(target_arch = "aarch64")]
use crate::board;
#[cfg(target_arch = "aarch64")]
use crate::partition;
use crate::partition::{Section, TableError};
#[cfg(target_arch = "aarch64")]
use crate::sd::{self, Host, Reg};
use crate::sd::{Card, SdError};
use crate::threads;

pub const BLOCK: usize = 512;
/// Which disk a disk ticket reads.
pub const MEMORY: u8 = 0;
pub const CARD: u8 = 1;

static MEMORY_DISK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/disk.img"));

/// The card, once found. Taken out while a thread is using it, so that
/// only one thread at a time talks to the controller.
enum Slot {
    NotStarted,
    Ready(Section, Card),
    InUse,
    /// Looked for, and not usable.
    Gone,
}

static SLOT: Lock<Slot> = Lock::new(Slot::NotStarted);

pub enum CardError {
    Sd(SdError),
    Table(TableError),
    AlreadyStarted,
    /// This machine has no SD card reader the kernel drives.
    #[cfg_attr(target_arch = "aarch64", allow(dead_code))]
    NoReader,
}

impl fmt::Display for CardError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let why = match self {
            CardError::Sd(SdError::NoCard) => "no card found",
            CardError::Sd(SdError::OldCard) => "an old card, before SDHC",
            CardError::Sd(SdError::Timeout(_)) => "the card stopped answering",
            CardError::Sd(SdError::Failed(_)) => "the card reported an error",
            CardError::Sd(SdError::BadAnswer) => "the card's answers made no sense",
            CardError::Sd(SdError::OutOfRange) => "the card is too small",
            CardError::Table(TableError::NoTable) => "no partition table",
            CardError::Table(TableError::BadEntry) => "a damaged partition table",
            CardError::Table(TableError::NoData) => "no data section",
            CardError::Table(TableError::NotFat32) => "the data section is not FAT32",
            CardError::Table(TableError::OutsideCard) => "the data section is outside the card",
            CardError::Table(TableError::Overlaps) => "the data section overlaps another",
            CardError::AlreadyStarted => "already started",
            CardError::NoReader => "this machine has no card reader",
        };
        f.write_str(why)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum DiskError {
    /// No such disk, or the card was not found.
    NoDisk,
    /// Past the end of the disk.
    OutOfRange,
    /// The card did not deliver the block.
    Failed,
}

/// The machine, as the SD driver needs it.
#[cfg(target_arch = "aarch64")]
struct Pi;

#[cfg(target_arch = "aarch64")]
impl Host for Pi {
    fn read(&mut self, register: Reg) -> u32 {
        board::emmc::read(register)
    }
    fn write(&mut self, register: Reg, value: u32) {
        board::emmc::write(register, value);
    }
    fn now_us(&mut self) -> u64 {
        now_us()
    }
    fn give_way(&mut self) {
        threads::give_way();
    }
}

/// Looks for a card and its data section. Once only, from a thread, as it
/// lets other threads run while it waits for the card (D91).
pub fn start_card() -> Result<Section, CardError> {
    let first = SLOT.with(|slot| {
        let first = matches!(slot, Slot::NotStarted);
        if first {
            *slot = Slot::InUse;
        }
        first
    });
    if !first {
        return Err(CardError::AlreadyStarted);
    }
    let found = find_card();
    SLOT.with(|slot| {
        *slot = match found {
            Ok((section, card)) => Slot::Ready(section, card),
            Err(_) => Slot::Gone,
        }
    });
    found.map(|(section, _)| section)
}

#[cfg(target_arch = "x86_64")]
fn find_card() -> Result<(Section, Card), CardError> {
    Err(CardError::NoReader)
}

#[cfg(target_arch = "x86_64")]
fn read_card(_: &Card, _: u64, _: &mut [u8; BLOCK]) -> Result<(), SdError> {
    Err(SdError::NoCard)
}

#[cfg(target_arch = "aarch64")]
fn read_card(card: &Card, block: u64, out: &mut [u8; BLOCK]) -> Result<(), SdError> {
    sd::read_block(&mut Pi, card, block, out)
}

#[cfg(target_arch = "aarch64")]
fn find_card() -> Result<(Section, Card), CardError> {
    board::emmc::route_pins();
    let card = sd::init(&mut Pi).map_err(CardError::Sd)?;
    let mut table = [0; BLOCK];
    sd::read_block(&mut Pi, &card, 0, &mut table).map_err(CardError::Sd)?;
    let section = partition::data_section(&table, card.blocks()).map_err(CardError::Table)?;
    Ok((section, card))
}

/// Copies block `block` of disk `which` into `out`. Returns how many
/// blocks the disk has.
pub fn read(which: u8, block: u64, out: &mut [u8; BLOCK]) -> Result<u64, DiskError> {
    match which {
        MEMORY => {
            let blocks = (MEMORY_DISK.len() / BLOCK) as u64;
            let start = usize::try_from(block)
                .ok()
                .filter(|_| block < blocks)
                .ok_or(DiskError::OutOfRange)?
                * BLOCK;
            let bytes = MEMORY_DISK
                .get(start..start + BLOCK)
                .ok_or(DiskError::OutOfRange)?;
            out.copy_from_slice(bytes);
            Ok(blocks)
        }
        CARD => {
            let (section, card) = take_card()?;
            let result = if block < section.count {
                read_card(&card, section.first + block, out).map_err(|_| DiskError::Failed)
            } else {
                Err(DiskError::OutOfRange)
            };
            SLOT.with(|slot| *slot = Slot::Ready(section, card));
            result.map(|()| section.count)
        }
        _ => Err(DiskError::NoDisk),
    }
}

/// Waits for the card to be free. Whoever has it gives it back within the
/// driver's time limits (D91).
fn take_card() -> Result<(Section, Card), DiskError> {
    loop {
        let taken = SLOT.with(|slot| match *slot {
            Slot::Ready(section, card) => {
                *slot = Slot::InUse;
                Some(Ok((section, card)))
            }
            Slot::InUse => None,
            Slot::NotStarted | Slot::Gone => Some(Err(DiskError::NoDisk)),
        });
        match taken {
            Some(result) => return result,
            None => threads::give_way(),
        }
    }
}
