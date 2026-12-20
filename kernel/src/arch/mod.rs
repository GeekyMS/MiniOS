//! Processor-specific code (ARMv8-A). One of the two places where `unsafe`
//! is allowed (D47); everything public here is safe to call.
use core::arch::{asm, global_asm};

pub mod lock;
pub mod memory;
#[cfg(feature = "qemu-test")]
pub mod qemu;
#[cfg(feature = "qemu-test")]
pub mod sabotage;
#[cfg(not(feature = "pi4"))]
pub mod timer;

global_asm!(include_str!("boot.s"));
global_asm!(include_str!("vectors.s"));
#[cfg(not(feature = "pi4"))]
global_asm!(include_str!("context.s"));

unsafe extern "C" {
    fn __park() -> !;
    #[cfg(not(feature = "pi4"))]
    fn switch_stacks(save: *mut usize, load: usize);
    #[cfg(not(feature = "pi4"))]
    fn begin_thread();
    fn __vectors();
}

/// The processor's state when something went wrong. Filled in by
/// `vectors.s`, which depends on this exact layout.
#[repr(C)]
pub struct Fault {
    /// Registers x0 to x30.
    pub x: [u64; 31],
    pub sp: u64,
    /// Where it happened.
    pub pc: u64,
    pub flags: u64,
    /// Why it happened, as the processor encodes it.
    pub syndrome: u64,
    /// The memory address involved, if any.
    pub address: u64,
    /// Which of the 16 vectors was taken.
    pub vector: u64,
}

impl Fault {
    pub fn kind(&self) -> &'static str {
        // Was the memory there, but not for this?
        let permission = self.syndrome & 0b11_1100 == 0b00_1100;
        let writing = self.syndrome & (1 << 6) != 0;
        match (self.vector, (self.syndrome >> 26) & 0x3f) {
            (4, 0x00) => "unknown or forbidden instruction",
            (4, 0x07) => "floating point in the kernel",
            (4, 0x0e) => "illegal processor state",
            (4, 0x21) if permission => "tried to run something that is not code",
            (4, 0x21) => "ran code at an address that is not there",
            (4, 0x22) => "misaligned code address",
            (4, 0x25) if memory::is_guard_page(self.address as usize) => {
                "ran off a stack or the heap"
            }
            (4, 0x25) if permission && writing => "wrote to read-only memory",
            (4, 0x25) => "used memory that is not there",
            (4, 0x26) => "misaligned stack",
            (4, 0x3c) => "breakpoint",
            (4, _) => "unexpected exception",
            (7, _) => "hardware memory error",
            _ => "exception of a kind that should never happen",
        }
    }
}

/// Called by `vectors.s`, on the emergency stack, with interrupts masked.
#[unsafe(no_mangle)]
extern "C" fn rust_fault(fault: &Fault) -> ! {
    crate::crash::on_fault(fault)
}

/// Called by `vectors.s` for every interrupt, with interrupts masked.
#[unsafe(no_mangle)]
extern "C" fn rust_irq() {
    #[cfg(not(feature = "pi4"))]
    crate::interrupts::handle();
    // Never enabled on this board (D54), so getting here is a bug.
    #[cfg(feature = "pi4")]
    panic!("interrupt on a board without interrupt support");
}

/// From now on faults are reported. Needs a working serial port.
pub fn enable_fault_reports() {
    // SAFETY: `__vectors` is a valid, aligned vector table that never goes
    // away.
    unsafe {
        asm!("msr vbar_el1, {}", "isb", in(reg) __vectors as *const () as u64,
             options(nostack));
    }
}

/// Lets interrupts and hardware memory errors through.
#[cfg(not(feature = "pi4"))]
pub fn enable_interrupts() {
    set_daif(0b1001 << 6);
}

/// Called by `context.s` when a new thread runs for the first time.
#[cfg(not(feature = "pi4"))]
// The address only passes through the assembly, which never calls it.
#[allow(improper_ctypes_definitions)]
#[unsafe(no_mangle)]
extern "C" fn rust_thread(entry: crate::threads::Entry, argument: usize) -> ! {
    crate::threads::begin(entry, argument)
}

/// Continues another thread. Returns when something switches back.
/// `load` must be a stack pointer saved by an earlier switch, or made by
/// `threads::first_frame`.
#[cfg(not(feature = "pi4"))]
pub fn switch(save: &'static core::sync::atomic::AtomicUsize, load: usize) {
    // SAFETY: `save` lives forever. Each thread has its own stack, which is
    // wiped only after the processor has left it.
    // Necessary: changing stacks is not possible in Rust.
    unsafe { switch_stacks(save.as_ptr(), load) };
}

/// Where a new thread's first switch goes.
#[cfg(not(feature = "pi4"))]
pub fn thread_start() -> usize {
    begin_thread as *const () as usize
}

/// Sleeps until the next interrupt.
#[cfg(not(feature = "pi4"))]
pub fn wait_for_interrupt() {
    // SAFETY: only pauses the core.
    unsafe { asm!("wfi", options(nostack, preserves_flags)) };
}

/// Called by `boot.s` on core 0, at EL1, with a stack, zeroed `.bss` and the boot
/// page tables.
#[unsafe(no_mangle)]
extern "C" fn rust_entry() -> ! {
    crate::kmain::kernel_main()
}

/// Chooses which kinds of interruption are held back.
fn set_daif(value: u64) {
    // SAFETY: the handlers save and restore everything they use. Data they
    // share with other code is only reached through atomics or `Lock`.
    unsafe { asm!("msr daif, {}", in(reg) value, options(nostack)) };
}

/// Stops this core for good, with interrupts masked.
pub fn halt() -> ! {
    set_daif(0xf << 6);
    // SAFETY: an endless loop that needs no stack or state.
    unsafe { __park() }
}

macro_rules! read_register {
    ($(#[$doc:meta])* $name:ident, $reg:literal) => {
        $(#[$doc])*
        pub fn $name() -> u64 {
            let value: u64;
            // SAFETY: reading this register has no side effects and is
            // allowed at EL1.
            unsafe {
                asm!(concat!("mrs {}, ", $reg), out(reg) value,
                     options(nomem, nostack, preserves_flags));
            }
            value
        }
    };
}

#[cfg(not(feature = "pi4"))]
use read_register;

read_register!(midr, "midr_el1");
read_register!(current_el_raw, "CurrentEL");
read_register!(daif, "daif");
#[cfg(feature = "test-selfcheck")]
read_register!(cpacr, "cpacr_el1");
#[cfg(feature = "test-selfcheck")]
read_register!(sctlr, "sctlr_el1");

/// The privilege level we run at: 1 for the kernel.
pub fn current_el() -> u64 {
    (current_el_raw() >> 2) & 3
}

/// Which processor model this is, such as 0xD03 for the Cortex-A53.
pub fn cpu_part() -> u64 {
    (midr() >> 4) & 0xfff
}
