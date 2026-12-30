//! The ARMv8-A processor of the Pi. Part of `arch` (D47).
use core::arch::{asm, global_asm};

#[cfg(not(feature = "pi4"))]
use super::lock;
use super::memory;

#[cfg(not(feature = "pi4"))]
pub mod programs;
#[cfg(feature = "qemu-test")]
pub mod qemu;
#[cfg(feature = "qemu-test")]
pub mod sabotage;
#[cfg(not(feature = "pi4"))]
pub mod timer;

global_asm!(include_str!("boot.s"));
global_asm!(include_str!("vectors.s"));
global_asm!(include_str!("user.s"));
global_asm!(include_str!("memory.s"));
#[cfg(not(feature = "pi4"))]
global_asm!(include_str!("context.s"));

unsafe extern "C" {
    fn __park() -> !;
    #[cfg(not(feature = "pi4"))]
    fn switch_stacks(save: *mut usize, load: usize);
    #[cfg(not(feature = "pi4"))]
    fn begin_thread();
    fn __vectors();
    #[cfg(not(feature = "pi4"))]
    fn enter_program(context: *mut Context) -> u64;
}

/// A program's registers while it is not running. `user.s` depends on this
/// exact layout.
#[cfg(not(feature = "pi4"))]
#[repr(C)]
pub struct Context {
    x: [u64; 31],
    sp: u64,
    pub pc: u64,
    /// Only its condition flags ever reach the processor.
    flags: u64,
    thread_pointer: u64,
    /// Its page tables and address-space number.
    memory: u64,
    /// Why it last stopped, as the processor encodes it.
    syndrome: u64,
    /// The memory address involved, if any.
    pub address: u64,
}

#[cfg(not(feature = "pi4"))]
pub enum Stopped {
    /// It made a request: the number is in x8.
    Request,
    /// It did something it may not do. Says what.
    Fault(&'static str),
    /// An interrupt, which has been handled. It can simply continue.
    Interrupted,
}

#[cfg(not(feature = "pi4"))]
impl Context {
    /// A program about to start: every register zero, so nothing from the
    /// kernel or an earlier program is left in them.
    pub fn new(pc: usize, sp: usize, memory: u64) -> Self {
        Self {
            x: [0; 31],
            sp: sp as u64,
            pc: pc as u64,
            flags: 0,
            thread_pointer: 0,
            memory,
            syndrome: 0,
            address: 0,
        }
    }

    /// The request it made: its number (x8) and arguments (x0 to x4).
    pub fn request(&self) -> (u64, [u64; 5]) {
        let x = &self.x;
        (x[8], [x[0], x[1], x[2], x[3], x[4]])
    }

    /// Puts the answer in x0, and the second part, if any, in x1.
    pub fn answer(&mut self, first: u64, second: Option<u64>) {
        self.x[0] = first;
        if let Some(second) = second {
            self.x[1] = second;
        }
    }

    /// Why it stopped, given whether an address is just below its stack.
    fn stopped(&mut self, stack_guard: impl Fn(u64) -> bool) -> Stopped {
        let class = (self.syndrome >> 26) & 0x3f;
        // The processor only sets the address for these. Otherwise it is
        // left over from someone else's fault.
        if !matches!(class, 0x20 | 0x22 | 0x24) {
            self.address = 0;
        }
        let kernel = self.address >= crate::paging::KERNEL_BASE as u64;
        let permission = self.syndrome & 0b11_1100 == 0b00_1100;
        let writing = self.syndrome & (1 << 6) != 0;
        Stopped::Fault(match class {
            0x15 => return Stopped::Request,
            0x24 if kernel => "touched kernel memory",
            0x24 if stack_guard(self.address) => "ran off its stack",
            0x24 if permission && writing => "wrote to read-only memory",
            0x24 => "touched memory that is not its own",
            0x20 if kernel => "tried to run kernel code",
            0x20 if permission => "tried to run something that is not code",
            0x20 => "ran code at an address that is not there",
            0x07 => "used floating point",
            0x00 | 0x01 | 0x18 => "used a forbidden instruction",
            0x0e => "illegal processor state",
            0x22 => "misaligned code address",
            0x26 => "misaligned stack",
            0x3c => "breakpoint",
            _ => "unexpected exception",
        })
    }
}

/// Runs a program until it makes a request, fails or is interrupted.
/// Must be called with interrupts on, so that an interrupt that stops the
/// program is handled as soon as this returns.
#[cfg(not(feature = "pi4"))]
pub fn run_program(context: &mut Context, stack_guard: impl Fn(u64) -> bool) -> Stopped {
    if daif() & (1 << 7) != 0 {
        panic!("a program would run with interrupts off");
    }
    // WHY: its page tables are written with ordinary stores; the processor
    // is only sure to see the newest entries after a barrier (D125).
    tables_changed();
    // SAFETY: `context` is borrowed for the whole call and laid out as
    // `user.s` expects. The program runs at EL0 under its own page tables,
    // which `space` built and audited, so it can only reach its own memory.
    // Necessary: changing privilege level is not possible in Rust.
    let why = lock::without_interrupts(|| unsafe { enter_program(context) });
    match why {
        0 => context.stopped(stack_guard),
        _ => Stopped::Interrupted,
    }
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

impl Fault {
    /// The details for a crash report, one line at a time.
    pub fn details(&self, line: &mut dyn FnMut(&str, u64)) {
        line("at", self.pc);
        line("address", self.address);
        line("stack", self.sp);
        line("syndrome", self.syndrome);
        line("flags", self.flags);
        for (i, value) in self.x.iter().enumerate() {
            let names = [
                "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12",
                "x13", "x14", "x15", "x16", "x17", "x18", "x19", "x20", "x21", "x22", "x23", "x24",
                "x25", "x26", "x27", "x28", "x29", "x30",
            ];
            line(names.get(i).copied().unwrap_or("x?"), *value);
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
#[cfg(feature = "test-selfcheck")]
read_register!(cntkctl, "cntkctl_el1");
#[cfg(feature = "test-selfcheck")]
read_register!(pmuserenr, "pmuserenr_el0");
#[cfg(feature = "test-selfcheck")]
read_register!(ttbr0, "ttbr0_el1");

/// The privilege level we run at: 1 for the kernel.
pub fn current_el() -> u64 {
    (current_el_raw() >> 2) & 3
}

/// Which processor model this is, such as 0xD03 for the Cortex-A53.
pub fn cpu_part() -> u64 {
    (midr() >> 4) & 0xfff
}

/// How the processor names the level the kernel runs at.
pub fn privilege_level() -> (&'static str, u64) {
    ("EL", current_el())
}

/// Masks interrupts and says whether they were masked before.
pub fn interrupts_off() -> u64 {
    let before = daif();
    set_daif(before | (1 << 7));
    before
}

/// Puts back what `interrupts_off` returned.
pub fn restore_interrupts(before: u64) {
    set_daif(before);
}

/// What the first switch to a new thread loads: registers x19 to x30. See
/// `context.s`.
#[cfg(not(feature = "pi4"))]
pub fn first_frame(entry: crate::threads::Entry, argument: usize) -> [usize; 12] {
    let mut registers = [0; 12];
    registers[0] = entry as usize;
    registers[1] = argument;
    registers[11] = thread_start();
    registers
}

unsafe extern "C" {
    fn switch_page_tables(physical: usize);
}

/// Switches the kernel to its real page tables, whose top table is at
/// `physical`.
pub fn use_kernel_tables(physical: usize) {
    // SAFETY: the new tables map everything the kernel uses at the address
    // it already has, with the access it needs (`memory::init`).
    // Necessary: only processor instructions can do this.
    unsafe { switch_page_tables(physical) };
}

/// Makes rules just added to the page tables visible to the processor.
#[cfg(not(feature = "pi4"))]
pub fn tables_changed() {
    // SAFETY: only waits for earlier writes to reach the table walker.
    // Necessary: there is no other way to wait for that.
    unsafe { asm!("dsb ishst", "isb", options(nostack)) };
}

/// Makes the processor forget what it remembers about one kernel page,
/// after its rule was changed or removed.
#[cfg(not(feature = "pi4"))]
pub fn forget_page(address: usize) {
    // SAFETY: only removes a remembered translation, which is looked up
    // again from the tables if needed.
    // Necessary: only processor instructions can do this.
    unsafe {
        asm!("dsb ishst", "tlbi vaae1, {}", "dsb ish", "isb",
             in(reg) (address >> 12) & ((1 << 44) - 1), options(nostack));
    }
}

/// Makes the processor forget everything it remembers about the memory of
/// one address-space number, before the number is used again.
#[cfg(not(feature = "pi4"))]
pub fn forget_address_space(number: u8) {
    // SAFETY: only removes remembered translations, which are looked up
    // again from the tables if needed.
    // Necessary: only processor instructions can do this.
    unsafe {
        asm!("dsb ishst", "tlbi aside1, {}", "dsb ish", "isb",
             in(reg) u64::from(number) << 48, options(nostack));
    }
}

/// What the processor needs to switch to a program's tables: the
/// address-space number and the top table.
#[cfg(not(feature = "pi4"))]
pub fn program_tables(number: u8, top: usize) -> u64 {
    (u64::from(number) << 48) | top as u64
}

/// The Pi has no door (D121): programs have tables of their own, and the
/// kernel's are separate.
pub fn audit_door() -> Result<(), &'static str> {
    Ok(())
}

/// What the kernel's view of program memory should be: the empty table of
/// `memory.s`, with address-space number 0.
#[cfg(feature = "test-selfcheck")]
pub fn no_program_memory() -> u64 {
    unsafe extern "C" {
        safe static __no_program_memory: u8;
    }
    (core::ptr::from_ref(&__no_program_memory).addr() - crate::paging::KERNEL_BASE) as u64
}

/// The state `boot.s` promises, for the self-check.
#[cfg(feature = "test-selfcheck")]
pub fn promised_state() -> alloc::vec::Vec<(&'static str, bool)> {
    alloc::vec![
        ("kernel runs at EL1", current_el() == 1),
        ("interrupts are masked", daif() == 0xf << 6),
        ("floating point is off", (cpacr() >> 20) & 3 == 0),
        ("memory rules are on", sctlr() & 1 == 1),
        ("writable memory never runs", sctlr() & (1 << 19) != 0),
        ("programs cannot pause interrupts", sctlr() & (1 << 9) == 0),
        ("programs cannot read the clock", cntkctl() & 0b11 == 0),
        ("programs cannot read the counters", pmuserenr() == 0),
        (
            "the kernel sees no program memory",
            ttbr0() == no_program_memory()
        ),
    ]
}
