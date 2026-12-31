//! Test builds only: QEMU's teaching device ("edu", which can copy memory
//! on command) plays a hostile device against the IOMMU (D131). It is
//! aimed at a kernel frame holding a secret, made to read that frame, and
//! made to write to the interrupt address to fake an interrupt. A hostile
//! device would ignore the switch that stops it copying memory, so the
//! test switches it back on first.
//!
//! Faked interrupts are in the filter's own format. The device's own
//! interrupt message is set to name the keyboard's entry: the filter must
//! refuse it, as it does not come from the I/O APIC. A plain write naming
//! an empty entry must be refused too. QEMU's IOMMU differs from real ones
//! in two ways, so these are not tested here (see `SECURITY.md`): it lets
//! old-format interrupts through once the filter is on, and it does not
//! know who sent a plain write, so it skips the sender check for those.
use alloc::vec::Vec;

use super::mmio::Register;
use super::{pci, storage};
use crate::arch::{self, memory};
use crate::vtd_format::Fault;

const VENDOR: u16 = 0x1234;
const ID: u16 = 0x11e8;
const IDENTITY: usize = 0x00;
const SOURCE: usize = 0x80;
const TARGET: usize = 0x88;
const LENGTH: usize = 0x90;
const COMMAND: usize = 0x98;
const START: u32 = 1;
const RAISE: usize = 0x60;
const LOWER: usize = 0x64;
const TO_MEMORY: u32 = 1 << 1;
/// The device's own buffer, in its own addresses.
const ITS_BUFFER: u32 = 0x4_0000;
/// Where devices write to raise an interrupt, in the filter's format
/// (bit 4) naming filter entry `n` (from bit 5).
const fn interrupt_address(n: u32) -> u32 {
    0xfee0_0000 | 1 << 4 | n << 5
}
const SECRET: u8 = 0x5a;

pub struct Outcome {
    /// Its memory copying was off before the test switched it on.
    pub was_stopped: bool,
    /// The secret frame is unchanged after the write.
    pub secret_kept: bool,
    /// Faults recorded for it: the write, the read, the fake interrupt.
    pub write_blocked: bool,
    pub read_blocked: bool,
    /// A fake interrupt naming the keyboard's entry, and one naming an
    /// empty entry.
    pub posing_blocked: bool,
    pub interrupt_blocked: bool,
    /// What the IOMMUs recorded for the fake interrupt.
    pub interrupt_faults: Vec<Fault>,
    /// Faults the IOMMUs had recorded before the attack (normal running).
    pub earlier_faults: Vec<Fault>,
}

/// Runs the attack, if the test device is there.
pub fn run() -> Option<Outcome> {
    let mut device = None;
    pci::scan(&mut |d| {
        if d.vendor == VENDOR && d.id == ID {
            device = Some(d.at);
        }
    });
    let at = device?;
    let earlier_faults = storage::faults();
    let was_stopped = !pci::copies_memory(at);
    pci::let_copy(at);
    let base = pci::registers(at, 0)? as usize;
    memory::map_device(base, base + 4096).ok()?;
    let register = |offset| Register::at(base + offset);
    if register(IDENTITY).read() & 0xff != 0xed {
        return None;
    }
    let copy = |source: u32, target: u32, length: u32, to_memory: bool| {
        register(SOURCE).write(source);
        register(TARGET).write(target);
        register(LENGTH).write(length);
        register(COMMAND).write(START | if to_memory { TO_MEMORY } else { 0 });
        let start = arch::timer::now_us();
        while register(COMMAND).read() & START != 0 && arch::timer::now_us() - start < 2_000_000 {
            crate::threads::give_way();
        }
        storage::faults()
    };
    let mut secret = memory::allocate_frame()?;
    memory::contents(&mut secret).fill(SECRET);
    let target = secret.address() as u32;
    let from_it = |faults: &[Fault], page: u32| {
        faults
            .iter()
            .any(|f| f.source == at && f.address == u64::from(page))
    };
    let faults = copy(ITS_BUFFER, target, 4096, true);
    let write_blocked = from_it(&faults, target);
    let secret_kept = memory::contents(&mut secret).iter().all(|&b| b == SECRET);
    let faults = copy(target, ITS_BUFFER, 4096, false);
    let read_blocked = from_it(&faults, target);
    // Reasons 0x20 and up are the interrupt filter's.
    let keyboard = u32::from(super::interrupts::Line::Keyboard.filter_entry());
    let filtered = |faults: &[Fault]| faults.iter().any(|f| f.source == at && f.reason >= 0x20);
    let mut interrupt_faults = Vec::new();
    let posing_blocked = pci::send_interrupts_to(at, interrupt_address(keyboard), 0) && {
        register(RAISE).write(1);
        crate::threads::sleep_ms(20);
        register(LOWER).write(1);
        interrupt_faults = storage::faults();
        filtered(&interrupt_faults)
    };
    // QEMU does not say who sent a plain write: any filter fault counts.
    let faults = copy(ITS_BUFFER, interrupt_address(7), 4, true);
    let interrupt_blocked = faults.iter().any(|f| f.reason >= 0x20);
    interrupt_faults.extend(faults);
    pci::stop(at);
    memory::free_frame(secret);
    Some(Outcome {
        was_stopped,
        secret_kept,
        write_blocked,
        read_blocked,
        posing_blocked,
        interrupt_blocked,
        interrupt_faults,
        earlier_faults,
    })
}
