//! The disks programs can read, a block at a time, through a disk ticket
//! (D84, D89): the memory disk built into the kernel, and the machine's
//! own disk: on the Pi the SD card's data section (D90), on a PC the
//! MiniOS partition of its SATA disk (D126), behind the IOMMU (D131).
//! Block numbers count from the start of that section, so nothing else on
//! the disk can be named.
use core::fmt;

use crate::arch::lock::Lock;
#[cfg(target_arch = "aarch64")]
use crate::arch::timer::now_us;
#[cfg(target_arch = "aarch64")]
use crate::board;
use crate::partition;
use crate::partition::{Section, TableError};
#[cfg(target_arch = "aarch64")]
use crate::sd::Card;
use crate::sd::SdError;
#[cfg(target_arch = "aarch64")]
use crate::sd::{self, Host, Reg};
use crate::threads;

/// The machine's own disk, as its driver knows it.
#[cfg(target_arch = "x86_64")]
type Card = board::ahci::Sata;
#[cfg(target_arch = "x86_64")]
use crate::board;

/// What the machine's own disk is called when the kernel reports on it.
#[cfg(target_arch = "aarch64")]
#[cfg_attr(
    any(feature = "test-programs", feature = "test-threads"),
    allow(dead_code)
)]
pub const NAME: &str = "SD card";
#[cfg(target_arch = "x86_64")]
#[cfg_attr(
    any(feature = "test-programs", feature = "test-threads"),
    allow(dead_code)
)]
pub const NAME: &str = "disk";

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
    #[cfg_attr(target_arch = "x86_64", allow(dead_code))]
    Sd(SdError),
    Table(TableError),
    AlreadyStarted,
    /// The PC's disk could not be used safely, or at all.
    #[cfg(target_arch = "x86_64")]
    Pc(board::storage::Why),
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
            CardError::Table(TableError::BadHeader) => "a damaged GPT header",
            CardError::Table(TableError::BadChecksum) => {
                "the GPT table does not match its checksum"
            }
            CardError::Table(TableError::TwoData) => "two MiniOS partitions",
            CardError::Table(TableError::Unreadable) => "the partition table could not be read",
            CardError::AlreadyStarted => "already started",
            #[cfg(target_arch = "x86_64")]
            CardError::Pc(why) => return write!(f, "{why}"),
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
    let (new, result) = match find_card() {
        Ok((section, card)) => (Slot::Ready(section, card), Ok(section)),
        Err(why) => (Slot::Gone, Err(why)),
    };
    SLOT.with(|slot| *slot = new);
    result
}

/// Turns the PC's disk on behind its IOMMU (D131) and finds MiniOS's
/// partition (D126).
#[cfg(target_arch = "x86_64")]
fn find_card() -> Result<(Section, Card), CardError> {
    let started = board::storage::start().map_err(CardError::Pc)?;
    crate::console::println!(
        "IOMMU: {} unit(s) on, every device blocked but the disk; the firmware {} it kept DMA protection on while it ran",
        started.units,
        if started.protected_startup {
            "says"
        } else {
            "does not say"
        }
    );
    let mut sata = started.sata;
    let blocks = sata.blocks();
    let section =
        partition::gpt_data_section(&mut |b, out| sata.read(b, out).map_err(|_| ()), blocks)
            .map_err(CardError::Table)?;
    Ok((section, sata))
}

#[cfg(target_arch = "x86_64")]
fn read_card(card: &mut Card, block: u64, out: &mut [u8; BLOCK]) -> Result<(), SdError> {
    card.read(block, out).map_err(|_| SdError::BadAnswer)
}

#[cfg(target_arch = "aarch64")]
fn read_card(card: &mut Card, block: u64, out: &mut [u8; BLOCK]) -> Result<(), SdError> {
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
            let (section, mut card) = take_card()?;
            let result = if block < section.count {
                read_card(&mut card, section.first + block, out).map_err(|_| DiskError::Failed)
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
        let taken = SLOT.with(|slot| match core::mem::replace(slot, Slot::InUse) {
            Slot::Ready(section, card) => Some(Ok((section, card))),
            Slot::InUse => None,
            other => {
                *slot = other;
                Some(Err(DiskError::NoDisk))
            }
        });
        match taken {
            Some(result) => return result,
            None => threads::give_way(),
        }
    }
}

/// Test builds only: aims the PC's disk at the kernel frame `physical`,
/// as a disk with hostile firmware might (D131). The IOMMU must stop it.
#[cfg(all(target_arch = "x86_64", feature = "test-programs"))]
pub fn aim_disk_at(physical: usize) -> Result<(), DiskError> {
    let (section, mut card) = take_card()?;
    let result = card.aim_at(physical as u64).map_err(|_| DiskError::Failed);
    SLOT.with(|slot| *slot = Slot::Ready(section, card));
    result
}
