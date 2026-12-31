//! A SATA disk behind an AHCI controller (D113): polled, with its
//! interrupts off (D127), and only ever read (D129). The disk reaches only
//! its mailbox and its buffer, at the addresses the IOMMU gives them
//! (D131): everything it writes there is copied out before anything looks
//! at it, and the amount it says it delivered is checked.
use core::sync::atomic::{Ordering, fence};

use super::mmio::Register;
use crate::arch::{self, memory};
use crate::frames::Frame;
use crate::vtd_format::{BUFFER, MAILBOX};

pub const BLOCK: usize = 512;
const PAGE: usize = 4096;

// The controller's registers.
const GLOBAL: usize = 0x04;
const IMPLEMENTED: usize = 0x0c;
const AHCI_ON: u32 = 1 << 31;
const INTERRUPTS_ON: u32 = 1 << 1;
/// Ports' registers start here, 0x80 apart; 32 ports at most.
const PORTS: usize = 0x100;
const PORTS_END: usize = PORTS + 32 * 0x80;

// One port's registers.
const LIST: usize = 0x00;
const LIST_HIGH: usize = 0x04;
const RECEIVED: usize = 0x08;
const RECEIVED_HIGH: usize = 0x0c;
const EVENTS: usize = 0x10;
const EVENTS_ON: usize = 0x14;
const CONTROL: usize = 0x18;
const TASK: usize = 0x20;
const SIGNATURE: usize = 0x24;
const LINK: usize = 0x28;
const ERRORS: usize = 0x30;
const ISSUED: usize = 0x38;

const START: u32 = 1;
const RECEIVE: u32 = 1 << 4;
const RECEIVING: u32 = 1 << 14;
const RUNNING: u32 = 1 << 15;
const BUSY: u32 = 1 << 7;
const DATA_REQUEST: u32 = 1 << 3;
const FAILED: u32 = 1;
const TASK_ERROR: u32 = 1 << 30;
/// A disk, as opposed to a CD drive or a port multiplier.
const SATA_DISK: u32 = 0x0000_0101;
const LINKED: u32 = 3;

// Where things are in the mailbox (the disk sees it at `MAILBOX`).
const COMMAND_LIST: usize = 0;
const RECEIVED_AREA: usize = 0x400;
const TABLE: usize = 0x800;
const PIECE: usize = TABLE + 0x80;

const IDENTIFY: u8 = 0xec;
const READ: u8 = 0x25;
const TIMEOUT_US: u64 = 1_000_000;

pub struct Sata {
    base: usize,
    port: usize,
    blocks: u64,
    mailbox: Frame,
    buffer: Frame,
}

impl Sata {
    fn register(&self, offset: usize) -> Register {
        Register::at(self.base + PORTS + 0x80 * self.port + offset)
    }

    fn controller(&self, offset: usize) -> Register {
        Register::at(self.base + offset)
    }

    fn wait(&self, done: impl Fn(&Self) -> bool, why: &'static str) -> Result<(), &'static str> {
        let start = arch::timer::now_us();
        while !done(self) {
            if arch::timer::now_us().saturating_sub(start) > TIMEOUT_US {
                return Err(why);
            }
            crate::threads::give_way();
        }
        Ok(())
    }

    /// How many blocks the disk has.
    pub fn blocks(&self) -> u64 {
        self.blocks
    }

    /// Runs one command that reads a block into the buffer, and copies it
    /// into `out`.
    fn run(&mut self, command: u8, block: u64, out: &mut [u8; BLOCK]) -> Result<(), &'static str> {
        self.run_into(command, block, BUFFER, out)
    }

    /// Like `run`, with the block sent to `target` as the disk sees
    /// addresses: always `BUFFER`, except in the confinement test.
    fn run_into(
        &mut self,
        command: u8,
        block: u64,
        target: u64,
        out: &mut [u8; BLOCK],
    ) -> Result<(), &'static str> {
        memory::contents(&mut self.buffer).fill(0);
        let mailbox = memory::contents(&mut self.mailbox);
        mailbox[..PIECE + 16].fill(0);
        // The command's header: a 5-word command, one piece of memory.
        let header = 5 | 1 << 16;
        mailbox[COMMAND_LIST..COMMAND_LIST + 4].copy_from_slice(&(header as u32).to_le_bytes());
        let table = (MAILBOX + TABLE as u64) as u32;
        mailbox[COMMAND_LIST + 8..COMMAND_LIST + 12].copy_from_slice(&table.to_le_bytes());
        // The command itself, as the disk expects it.
        let b = block.to_le_bytes();
        let fis = [
            0x27,
            0x80,
            command,
            0,
            b[0],
            b[1],
            b[2],
            1 << 6,
            b[3],
            b[4],
            b[5],
            0,
            u8::from(command == READ),
            0,
            0,
            0,
        ];
        mailbox[TABLE..TABLE + fis.len()].copy_from_slice(&fis);
        // Where the block goes: the buffer, 512 bytes.
        mailbox[PIECE..PIECE + 4].copy_from_slice(&(target as u32).to_le_bytes());
        mailbox[PIECE + 12..PIECE + 16].copy_from_slice(&(BLOCK as u32 - 1).to_le_bytes());
        // WHY: everything above must be in memory before the disk is told.
        fence(Ordering::SeqCst);
        self.register(EVENTS).write(u32::MAX);
        self.register(ISSUED).write(1);
        let finished = self.wait(
            |me| {
                me.register(ISSUED).read() & 1 == 0 || me.register(EVENTS).read() & TASK_ERROR != 0
            },
            "the disk did not answer",
        );
        fence(Ordering::SeqCst);
        finished?;
        if self.register(EVENTS).read() & TASK_ERROR != 0
            || self.register(TASK).read() & FAILED != 0
        {
            return Err("the disk reported an error");
        }
        // What the disk says it delivered: it wrote this, so it is checked.
        let mailbox = memory::contents(&mut self.mailbox);
        let delivered = u32::from_le_bytes([mailbox[4], mailbox[5], mailbox[6], mailbox[7]]);
        if delivered as usize != BLOCK {
            return Err("the disk delivered the wrong amount");
        }
        out.copy_from_slice(&memory::contents(&mut self.buffer)[..BLOCK]);
        Ok(())
    }

    /// Test builds only: tells the disk to put block 0 at `address`,
    /// which it should only ever see through the IOMMU (D131).
    #[cfg(feature = "test-programs")]
    pub fn aim_at(&mut self, address: u64) -> Result<(), &'static str> {
        self.run_into(READ, 0, address, &mut [0; BLOCK])
    }

    /// Copies block `block` of the disk into `out`.
    pub fn read(&mut self, block: u64, out: &mut [u8; BLOCK]) -> Result<(), &'static str> {
        if block >= self.blocks {
            return Err("past the end of the disk");
        }
        self.run(READ, block, out)
    }
}

/// Finds the first SATA disk on the controller whose registers are at
/// `base`, and gets it ready. `mailbox` and `buffer` are the frames the
/// IOMMU lets it reach at `MAILBOX` and `BUFFER`.
pub fn start(base: usize, mailbox: Frame, buffer: Frame) -> Result<Sata, &'static str> {
    let first = base / PAGE * PAGE;
    let end = (base + PORTS_END).next_multiple_of(PAGE);
    memory::map_device(first, end)
        .map_err(|_| "the disk controller's registers cannot be mapped")?;
    let mut sata = Sata {
        base,
        port: 0,
        blocks: 0,
        mailbox,
        buffer,
    };
    let global = sata.controller(GLOBAL);
    global.write(AHCI_ON);
    global.write((global.read() | AHCI_ON) & !INTERRUPTS_ON);
    let implemented = sata.controller(IMPLEMENTED).read();
    sata.port = (0..32)
        .filter(|p| implemented & (1 << p) != 0)
        .find(|&p| {
            sata.port = p;
            sata.register(LINK).read() & 0xf == LINKED
                && sata.register(SIGNATURE).read() == SATA_DISK
        })
        .ok_or("no SATA disk on the controller")?;

    // Stopped, then pointed at the mailbox, then started again.
    let control = sata.register(CONTROL);
    control.write(control.read() & !START);
    sata.wait(
        |me| me.register(CONTROL).read() & RUNNING == 0,
        "the disk would not stop",
    )?;
    control.write(control.read() & !RECEIVE);
    sata.wait(
        |me| me.register(CONTROL).read() & RECEIVING == 0,
        "the disk would not stop",
    )?;
    sata.register(LIST)
        .write((MAILBOX + COMMAND_LIST as u64) as u32);
    sata.register(LIST_HIGH).write(0);
    sata.register(RECEIVED)
        .write((MAILBOX + RECEIVED_AREA as u64) as u32);
    sata.register(RECEIVED_HIGH).write(0);
    sata.register(EVENTS_ON).write(0);
    sata.register(ERRORS).write(u32::MAX);
    sata.register(EVENTS).write(u32::MAX);
    control.write(control.read() | RECEIVE);
    sata.wait(
        |me| me.register(TASK).read() & (BUSY | DATA_REQUEST) == 0,
        "the disk stayed busy",
    )?;
    control.write(control.read() | START);

    let mut identity = [0; BLOCK];
    sata.run(IDENTIFY, 0, &mut identity)?;
    let word = |n: usize| u64::from(u16::from_le_bytes([identity[2 * n], identity[2 * n + 1]]));
    // Word 83 bit 10: 48-bit block numbers; their count is words 100 to 103.
    sata.blocks = if word(83) & (1 << 10) != 0 {
        word(100) | word(101) << 16 | word(102) << 32 | word(103) << 48
    } else {
        word(60) | word(61) << 16
    };
    if sata.blocks == 0 {
        return Err("the disk says it has no blocks");
    }
    Ok(sata)
}
