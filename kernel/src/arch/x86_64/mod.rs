//! The x86-64 processor of a PC (D39, D110). Part of `arch` (D47).
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU64, Ordering};

use super::memory;
use crate::handover::Handover;
use crate::paging::KERNEL_BASE;

mod cpu;
mod descriptors;
#[cfg(feature = "qemu-test")]
pub mod qemu;
#[cfg(feature = "qemu-test")]
pub mod sabotage;
pub mod timer;

pub use cpu::{protect, random};

global_asm!(include_str!("boot.s"));
global_asm!(include_str!("vectors.s"));
global_asm!(include_str!("context.s"));

unsafe extern "C" {
    fn __park() -> !;
    fn switch_stacks(save: *mut usize, load: usize);
    fn begin_thread();
}

/// The processor's state when something went wrong. Filled in by
/// `vectors.s`, which depends on this exact layout.
#[repr(C)]
pub struct Fault {
    /// rax, rbx, rcx, rdx, rsi, rdi, rbp, r8 to r15.
    pub registers: [u64; 15],
    /// Which kind of exception, or 256 for one that should never happen.
    pub vector: u64,
    /// More about it, as the processor encodes it.
    pub error: u64,
    /// Where it happened.
    pub pc: u64,
    pub code_segment: u64,
    pub flags: u64,
    pub sp: u64,
    pub stack_segment: u64,
    /// The memory address involved, if any.
    pub address: u64,
}

impl Fault {
    pub fn kind(&self) -> &'static str {
        // What a memory fault's error code says.
        let present = self.error & 1 != 0;
        let writing = self.error & (1 << 1) != 0;
        let running = self.error & (1 << 4) != 0;
        let guard = memory::is_guard_page(self.address as usize);
        match self.vector {
            0 => "division by zero",
            2 => "hardware alarm (NMI)",
            3 => "breakpoint",
            6 => "unknown or forbidden instruction",
            7 => "floating point in the kernel",
            // A fault while starting to handle another: on a PC this is how
            // running off a stack shows, as the processor cannot save
            // anything on it.
            8 if guard => "ran off a stack or the heap",
            8 => "a fault while handling a fault",
            13 => "forbidden instruction or address",
            14 if guard => "ran off a stack or the heap",
            14 if running && present => "tried to run something that is not code",
            14 if running => "ran code at an address that is not there",
            14 if present && writing => "wrote to read-only memory",
            14 if present => "touched memory it may not",
            14 => "used memory that is not there",
            17 => "misaligned access",
            18 => "hardware memory error",
            21 => "broke the return-address protection",
            256 => "interrupt of a kind that should never happen",
            _ => "unexpected exception",
        }
    }

    /// The details for a crash report, one line at a time.
    pub fn details(&self, line: &mut dyn FnMut(&str, u64)) {
        line("at", self.pc);
        line("address", self.address);
        line("stack", self.sp);
        line("vector", self.vector);
        line("error", self.error);
        line("flags", self.flags);
        let names = [
            "rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rbp", "r8", "r9", "r10", "r11", "r12",
            "r13", "r14", "r15",
        ];
        for (name, value) in names.iter().zip(self.registers) {
            line(name, value);
        }
    }
}

/// Called by `boot.s` with the stack set up, `.bss` zeroed and our own
/// segments, still on the loader's page tables.
#[unsafe(no_mangle)]
extern "C" fn rust_entry(handover: usize) -> ! {
    // Faults are reported from here on.
    descriptors::init();
    let size = size_of::<Handover>();
    let readable =
        handover.is_multiple_of(8) && handover.checked_add(size).is_some_and(|end| end <= 1 << 32);
    let copy = if readable {
        // SAFETY: the loader's tables map the first 4 GB at KERNEL_BASE, and
        // the loader left the handover there. Any bits are a valid
        // `Handover`, which is checked before use. Read once, before those
        // tables are replaced.
        // Necessary: nothing safe turns an address into memory.
        unsafe {
            core::ptr::with_exposed_provenance::<Handover>(KERNEL_BASE + handover).read_volatile()
        }
    } else {
        Handover {
            magic: 0,
            ..Handover::new()
        }
    };
    crate::board::receive_handover(copy);
    crate::kmain::kernel_main()
}

/// Called by `vectors.s`, on the emergency stack, with interrupts off.
#[unsafe(no_mangle)]
extern "C" fn rust_fault(fault: &Fault) -> ! {
    crate::crash::on_fault(fault)
}

/// Called by `vectors.s` for every interrupt, with interrupts off.
#[unsafe(no_mangle)]
extern "C" fn rust_irq(vector: u64) {
    crate::board::interrupts::arrived(vector);
    crate::interrupts::handle();
}

/// On a PC faults are reported from the moment the kernel starts
/// (`rust_entry`), so there is nothing left to do here.
pub fn enable_fault_reports() {}

/// How the processor names the level the kernel runs at.
pub fn privilege_level() -> (&'static str, u64) {
    let segment: u64;
    // SAFETY: only reads the code segment number.
    unsafe { asm!("mov {:r}, cs", out(reg) segment, options(nomem, nostack, preserves_flags)) };
    ("ring ", segment & 3)
}

const INTERRUPTS_ON: u64 = 1 << 9;

/// Turns interrupts off and returns the flags from before.
pub fn interrupts_off() -> u64 {
    let flags: u64;
    // SAFETY: saves the flags and clears the interrupt flag. The handlers
    // save and restore everything they use.
    unsafe { asm!("pushfq", "pop {}", "cli", out(reg) flags, options(nomem)) };
    flags
}

/// Puts back what `interrupts_off` returned.
pub fn restore_interrupts(before: u64) {
    if before & INTERRUPTS_ON != 0 {
        enable_interrupts();
    }
}

pub fn enable_interrupts() {
    // SAFETY: the handlers save and restore everything they use. Data they
    // share with other code is only reached through atomics or `Lock`.
    unsafe { asm!("sti", options(nomem, nostack)) };
}

/// Sleeps until the next interrupt. Interrupts must be on.
pub fn wait_for_interrupt() {
    // SAFETY: only pauses the core.
    unsafe { asm!("hlt", options(nomem, nostack, preserves_flags)) };
}

/// Stops this core for good, with interrupts off.
pub fn halt() -> ! {
    // SAFETY: an endless loop that needs no stack or state.
    unsafe { __park() }
}

/// Called by `context.s` when a new thread runs for the first time.
// The address only passes through the assembly, which never calls it.
#[allow(improper_ctypes_definitions)]
#[unsafe(no_mangle)]
extern "C" fn rust_thread(entry: crate::threads::Entry, argument: usize) -> ! {
    crate::threads::begin(entry, argument)
}

/// Continues another thread. Returns when something switches back.
/// `load` must be a stack pointer saved by an earlier switch, or made by
/// `first_frame`.
pub fn switch(save: &'static core::sync::atomic::AtomicUsize, load: usize) {
    // SAFETY: `save` lives forever. Each thread has its own stack, which is
    // wiped only after the processor has left it.
    // Necessary: changing stacks is not possible in Rust.
    unsafe { switch_stacks(save.as_ptr(), load) };
}

/// What the first switch to a new thread loads: r15, r14, r13, r12, rbx,
/// rbp, and where to return to. See `context.s`.
pub fn first_frame(entry: crate::threads::Entry, argument: usize) -> [usize; 7] {
    let mut frame = [0; 7];
    frame[3] = entry as usize; // r12
    frame[2] = argument; // r13
    frame[6] = begin_thread as *const () as usize;
    frame
}

/// The kernel's top table. Only its last entry is ever used: the kernel's
/// half. The rest stays empty, so the kernel sees no program memory.
#[repr(C, align(4096))]
struct Top([AtomicU64; 512]);

static TOP: Top = Top([const { AtomicU64::new(0) }; 512]);

fn top_physical() -> usize {
    (&raw const TOP).addr() - KERNEL_BASE
}

/// Switches the kernel to its real page tables. `physical` is the table for
/// the kernel's half.
pub fn use_kernel_tables(physical: usize) {
    TOP.0[511].store(crate::paging::kernel_half(physical), Ordering::Relaxed);
    // SAFETY: the new tables map everything the kernel uses at the address
    // it already has, with the access it needs (`memory::init`). Global
    // pages from the loader's tables are not used: none are global.
    // Necessary: only processor instructions can do this.
    unsafe { asm!("mov cr3, {}", in(reg) top_physical(), options(nostack, preserves_flags)) };
}

/// Makes rules just added to the page tables visible to the processor. A
/// PC needs nothing for that: it never remembers that a page was missing.
pub fn tables_changed() {
    core::sync::atomic::compiler_fence(Ordering::SeqCst);
}

/// Makes the processor forget what it remembers about one kernel page,
/// after its rule was changed or removed.
#[allow(dead_code)]
pub fn forget_page(address: usize) {
    // SAFETY: only removes a remembered translation, which is looked up
    // again from the tables if needed.
    // Necessary: only processor instructions can do this.
    unsafe { asm!("invlpg [{}]", in(reg) address, options(nostack, preserves_flags)) };
}

/// Whether the kernel's top table shows nothing but the kernel's half.
#[cfg(feature = "test-selfcheck")]
fn sees_no_program_memory() -> bool {
    let cr3: usize;
    // SAFETY: only reads which tables are in use.
    unsafe { asm!("mov {}, cr3", out(reg) cr3, options(nomem, nostack, preserves_flags)) };
    cr3 & !0xfff == top_physical() && TOP.0[..511].iter().all(|e| e.load(Ordering::Relaxed) == 0)
}

/// The state `boot.s` and `protect` promise, for the self-check.
#[cfg(feature = "test-selfcheck")]
pub fn promised_state() -> alloc::vec::Vec<(&'static str, bool)> {
    let mut checks = cpu::promised_state();
    checks.push((
        "the kernel sees no program memory",
        sees_no_program_memory(),
    ));
    checks.push(("interrupts are off", interrupts_off() & INTERRUPTS_ON == 0));
    checks.push(("kernel runs in ring 0", privilege_level().1 == 0));
    checks
}
