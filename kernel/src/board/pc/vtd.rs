//! An Intel IOMMU (VT-d, D127, D131, D132). Each unit is switched on with
//! every device it watches blocked; only the disk, if this unit watches
//! it, gets its two pages. Interrupts are filtered with nothing let
//! through but the I/O APIC's two lines. The tables live in kernel frames
//! no device is given, and are never freed.
use alloc::vec::Vec;

use super::mmio::Register;
use crate::acpi::{Bdf, Unit};
use crate::arch::{self, memory};
use crate::frames::Frame;
#[cfg(feature = "test-programs")]
use crate::vtd_format::Fault;
use crate::vtd_format::{self as format};

const PAGE: usize = 4096;
const CAPABILITIES: usize = 0x08;
const EXTENDED: usize = 0x10;
const COMMAND: usize = 0x18;
const STATUS: usize = 0x1c;
const ROOT: usize = 0x20;
const CONTEXT_COMMAND: usize = 0x28;
const FAULT_STATUS: usize = 0x34;
const FAULT_EVENTS: usize = 0x38;
const QUEUE_HEAD: usize = 0x80;
const QUEUE_TAIL: usize = 0x88;
const QUEUE: usize = 0x90;
const FILTER_TABLE: usize = 0xb8;

// Bits of the command and status registers.
const TRANSLATING: u32 = 1 << 31;
const ROOT_SET: u32 = 1 << 30;
const QUEUE_ON: u32 = 1 << 26;
const FILTER_ON: u32 = 1 << 25;
const FILTER_SET: u32 = 1 << 24;
const OLD_FORMAT_ALLOWED: u32 = 1 << 23;
/// Status bits that stay as they are when another command is written.
const LASTING: u32 = TRANSLATING | QUEUE_ON | FILTER_ON | OLD_FORMAT_ALLOWED;

// Bits of the extended capabilities.
const COHERENT: u64 = 1;
const HAS_QUEUE: u64 = 1 << 1;
const HAS_FILTER: u64 = 1 << 3;

/// The filter table has 256 entries: one page, size field 7.
const FILTER_SIZE: u64 = 7;
/// The queue has 256 entries of 16 bytes: one page.
const QUEUE_ENTRIES: usize = 256;
/// The disk's domain: any number but 0, which some IOMMUs keep.
const DISK_DOMAIN: u16 = 1;
const TIMEOUT_US: u64 = 100_000;

/// The disk: where it is, and the two frames it may reach (D131).
pub struct DiskPages {
    pub at: Bdf,
    pub mailbox: usize,
    pub buffer: usize,
}

/// An interrupt let through the filter (D132).
pub struct Line {
    pub index: u16,
    pub vector: u8,
    pub destination: u8,
    pub source: Bdf,
}

pub struct Iommu {
    base: usize,
    extended: u64,
    capabilities: u64,
    tail: usize,
    /// Kept for as long as the IOMMU runs, which is for ever.
    _tables: Vec<Frame>,
    queue: Frame,
}

fn put(frame: &mut Frame, at: usize, value: u64) {
    memory::contents(frame)[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

/// Writes a frame out of the caches if the IOMMU does not look in them.
fn write_back(extended: u64, frame: &mut Frame) {
    if extended & COHERENT == 0 {
        arch::write_back(memory::contents(frame));
    }
}

fn frame() -> Result<Frame, &'static str> {
    memory::allocate_frame().ok_or("no memory for the IOMMU's tables")
}

impl Iommu {
    fn read(&self, offset: usize) -> u32 {
        Register::at(self.base + offset).read()
    }

    fn write(&self, offset: usize, value: u32) {
        Register::at(self.base + offset).write(value);
    }

    fn read64(&self, offset: usize) -> u64 {
        u64::from(self.read(offset)) | u64::from(self.read(offset + 4)) << 32
    }

    /// Low half first: some registers act when their high half is written.
    fn write64(&self, offset: usize, value: u64) {
        self.write(offset, value as u32);
        self.write(offset + 4, (value >> 32) as u32);
    }

    fn wait(&self, done: impl Fn(&Self) -> bool, why: &'static str) -> Result<(), &'static str> {
        let start = arch::timer::now_us();
        while !done(self) {
            if arch::timer::now_us().saturating_sub(start) > TIMEOUT_US {
                return Err(why);
            }
            core::hint::spin_loop();
        }
        Ok(())
    }

    /// Sends one command, keeping the lasting ones, and waits for it.
    fn command(&self, bit: u32) -> Result<(), &'static str> {
        let lasting = self.read(STATUS) & LASTING;
        self.write(COMMAND, lasting | bit);
        self.wait(|me| me.read(STATUS) & bit != 0, "the IOMMU did not answer")
    }

    /// Puts a request on the queue and waits until it and everything before
    /// it are done.
    fn queued(&mut self, request: [u64; 2]) -> Result<(), &'static str> {
        // WHY: a wait request after it; once the queue's head has passed
        // that, the request before it is finished (fence bit set).
        for r in [request, [5 | 1 << 6, 0]] {
            let at = self.tail * 16;
            put(&mut self.queue, at, r[0]);
            put(&mut self.queue, at + 8, r[1]);
            self.tail = (self.tail + 1) % QUEUE_ENTRIES;
        }
        write_back(self.extended, &mut self.queue);
        self.write64(QUEUE_TAIL, (self.tail * 16) as u64);
        let tail = (self.tail * 16) as u64;
        self.wait(
            |me| me.read64(QUEUE_HEAD) & 0x7fff0 == tail,
            "the IOMMU did not work through its queue",
        )?;
        if self.read(FAULT_STATUS) & (1 << 4) != 0 {
            return Err("the IOMMU refused a request on its queue");
        }
        Ok(())
    }

    /// The faults recorded since the last call, cleared as they are read:
    /// devices blocked, and interrupts the filter stopped.
    #[cfg(feature = "test-programs")]
    pub fn faults(&self) -> Vec<Fault> {
        let first = ((self.capabilities >> 24) & 0x3ff) as usize * 16;
        let count = ((self.capabilities >> 40) & 0xff) as usize + 1;
        let mut found = Vec::new();
        for i in 0..count {
            let at = first + 16 * i;
            if let Some(f) = format::fault([self.read64(at), self.read64(at + 8)]) {
                found.push(f);
                // Writing 1 to the "fault" bit clears it.
                self.write(at + 12, 1 << 31);
            }
        }
        // Overflow and "pending" are cleared the same way.
        self.write(FAULT_STATUS, self.read(FAULT_STATUS) & 0b11);
        found
    }
}

/// Switches one IOMMU unit on: every device it watches blocked but `disk`,
/// if given, and every interrupt blocked but `lines`.
pub fn start(unit: &Unit, disk: Option<&DiskPages>, lines: &[Line]) -> Result<Iommu, &'static str> {
    let base = usize::try_from(unit.base).map_err(|_| "the IOMMU is out of reach")?;
    memory::map_device(base, base + PAGE).map_err(|_| "the IOMMU's registers cannot be mapped")?;
    let mut me = Iommu {
        base,
        extended: 0,
        capabilities: 0,
        tail: 0,
        _tables: Vec::new(),
        queue: frame()?,
    };
    me.capabilities = me.read64(CAPABILITIES);
    me.extended = me.read64(EXTENDED);
    if me.extended & HAS_QUEUE == 0 || me.extended & HAS_FILTER == 0 {
        return Err("this IOMMU cannot filter interrupts");
    }
    let levels =
        format::levels(me.capabilities).ok_or("this IOMMU's table sizes are unknown to MiniOS")?;
    let flush = ((me.extended >> 8) & 0x3ff) as usize * 16 + 8;
    let faults = ((me.capabilities >> 24) & 0x3ff) as usize * 16;
    let fault_count = ((me.capabilities >> 40) & 0xff) as usize + 1;
    if flush + 8 > PAGE || faults + 16 * fault_count > PAGE {
        return Err("the IOMMU's registers spill past their page");
    }
    if me.read(STATUS) & (QUEUE_ON | FILTER_ON) != 0 {
        return Err("the firmware left the IOMMU's queue or filter on");
    }
    // Faults are read, never signalled: no interrupt for them (D127).
    me.write(FAULT_EVENTS, 1 << 31);

    let mut tables = Vec::new();
    let mut root = frame()?;
    if let Some(disk) = disk {
        let mut context = frame()?;
        let mut levels_down: Vec<Frame> = Vec::new();
        for _ in 0..levels {
            levels_down.push(frame()?);
        }
        // From the top (`levels`) to the last level (1), each through its
        // entry 0 to the next; the last holds the mailbox and the buffer.
        for level in (2..=levels).rev() {
            let next = levels_down[level as usize - 2].address() as u64;
            let this = &mut levels_down[level as usize - 1];
            put(
                this,
                8 * format::index(format::MAILBOX, level),
                format::page_entry(next, true),
            );
        }
        let last = &mut levels_down[0];
        let mailbox = format::page_entry(disk.mailbox as u64, true);
        let buffer = format::page_entry(disk.buffer as u64, true);
        put(last, 8 * format::index(format::MAILBOX, 1), mailbox);
        put(last, 8 * format::index(format::BUFFER, 1), buffer);
        let top = levels_down[levels as usize - 1].address() as u64;
        let device = usize::from(disk.at & 0xff);
        let [low, high] = format::context_entry(top, levels, DISK_DOMAIN);
        put(&mut context, 16 * device, low);
        put(&mut context, 16 * device + 8, high);
        let bus = usize::from(disk.at >> 8);
        let [low, high] = format::root_entry(context.address() as u64);
        put(&mut root, 16 * bus, low);
        put(&mut root, 16 * bus + 8, high);
        tables.push(context);
        tables.append(&mut levels_down);
    }
    let mut filter = frame()?;
    for line in lines {
        let [low, high] = format::interrupt_entry(line.vector, line.destination, line.source);
        let at = 16 * usize::from(line.index);
        put(&mut filter, at, low);
        put(&mut filter, at + 8, high);
    }
    let (root_at, filter_at) = (root.address(), filter.address());
    tables.push(root);
    tables.push(filter);
    for t in &mut tables {
        write_back(me.extended, t);
    }
    me._tables = tables;

    // The device tables, then forget anything cached from before. Done
    // through registers, before the queue is on.
    me.write64(ROOT, root_at as u64);
    me.command(ROOT_SET)?;
    me.write64(CONTEXT_COMMAND, 1 << 63 | 1 << 61);
    me.wait(
        |me| me.read64(CONTEXT_COMMAND) >> 63 == 0,
        "the IOMMU did not answer",
    )?;
    me.write64(flush, 1 << 63 | 1 << 60);
    me.wait(|me| me.read64(flush) >> 63 == 0, "the IOMMU did not answer")?;

    // The filter, through the queue it needs.
    me.write64(QUEUE, me.queue.address() as u64);
    me.write64(QUEUE_TAIL, 0);
    me.command(QUEUE_ON)?;
    me.write64(FILTER_TABLE, filter_at as u64 | FILTER_SIZE);
    me.command(FILTER_SET)?;
    // Forget every cached filter entry.
    me.queued([4, 0])?;
    me.command(FILTER_ON)?;
    if me.read(STATUS) & OLD_FORMAT_ALLOWED != 0 {
        return Err("the IOMMU lets old-format interrupts through");
    }
    me.command(TRANSLATING)?;
    Ok(me)
}
