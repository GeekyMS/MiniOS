//! Deliberate misbehaviour, so tests can see the defenses work (test builds
//! only).
#![allow(dead_code)]
use core::arch::asm;

/// Uses a floating-point instruction, which the kernel forbids itself.
pub fn use_floating_point() {
    // SAFETY: expected to fault. If it does not, it only clears d0, which no
    // code in this soft-float kernel uses.
    unsafe {
        asm!(
            ".arch_extension fp",
            "fmov d0, xzr",
            options(nomem, nostack)
        )
    };
}

/// Calls up to the hypervisor level.
pub fn call_el2() {
    // SAFETY: expected to stop the core.
    unsafe { asm!("hvc #0", options(nostack), clobber_abi("C")) };
}

/// Calls the firmware level.
pub fn call_el3() {
    // SAFETY: expected to stop the core.
    unsafe {
        asm!(
            ".inst 0xd4000003", /* smc #0 */
            options(nostack),
            clobber_abi("C")
        )
    };
}

/// Destroys the stack pointer, then uses it.
pub fn break_the_stack() -> ! {
    // SAFETY: deliberately not sound: it must fault on the first access and
    // never continue.
    unsafe {
        asm!(
            "mov x0, #0x90000000",
            "mov sp, x0",
            "str xzr, [sp, #-16]!",
            "b __park",
            options(noreturn)
        );
    }
}

/// Makes the firmware send cores 1-3 into `_start`, as a misbehaving
/// firmware would.
pub fn wake_other_cores() {
    unsafe extern "C" {
        fn _start();
    }
    for core in 1..4 {
        let slot =
            core::ptr::without_provenance_mut::<u64>(crate::paging::KERNEL_BASE + 0xd8 + 8 * core);
        // SAFETY: the firmware's wait loop reads each core's start address
        // from this slot; nothing else uses it.
        unsafe {
            slot.write_volatile(_start as *const () as u64 - crate::paging::KERNEL_BASE as u64)
        };
    }
    // SAFETY: wakes cores waiting in `wfe`, touches no memory of ours.
    unsafe { asm!("dsb sy", "sev", options(nostack)) };
}

/// Fills the registers an interrupt handler may use, sits through several
/// interrupts, and returns whether every value is still there.
#[cfg(not(feature = "pi4"))]
pub fn registers_survive_interrupts() -> bool {
    let damage: u64;
    // SAFETY: changes only registers that are declared below.
    unsafe {
        asm!(
            ".irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,30",
            "mov x\\n, #(\\n + 1000)",
            ".endr",
            ".rept 10",
            "wfi",
            ".endr",
            "mov x20, xzr",
            ".irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,30",
            "sub x\\n, x\\n, #(\\n + 1000)",
            "orr x20, x20, x\\n",
            ".endr",
            out("x20") damage,
            clobber_abi("C"),
        );
    }
    damage == 0
}

fn poke(address: usize) {
    // SAFETY: deliberately not sound: it must fault.
    unsafe { core::ptr::with_exposed_provenance_mut::<u32>(address).write_volatile(0) };
}

/// Overwrites the kernel's own code.
pub fn write_code() {
    poke(poke as fn(usize) as usize);
}

/// Overwrites a constant.
pub fn write_constant() {
    static CONSTANT: u32 = 1;
    poke((&raw const CONSTANT).expose_provenance());
}

/// Puts an instruction (`ret`) in ordinary memory and runs it.
pub fn run_data() {
    let data = alloc::boxed::Box::new(0xd65f_03c0_u32);
    // SAFETY: deliberately not sound: it must fault.
    let code: extern "C" fn() = unsafe { core::mem::transmute(&raw const *data) };
    code();
}

pub fn read_null() {
    // SAFETY: deliberately not sound: it must fault.
    unsafe { core::ptr::without_provenance::<u32>(0).read_volatile() };
}

/// Writes past the end of the heap.
pub fn overflow_heap() {
    poke(heap().as_ptr_range().end.expose_provenance());
}

fn heap() -> &'static [core::sync::atomic::AtomicU8] {
    let (start, size) = super::memory::heap_area();
    // SAFETY: the heap is always mapped. Tests only look while nothing else
    // is running.
    unsafe { core::slice::from_raw_parts(start.cast(), size) }
}

/// How many times `pattern` is anywhere in the kernel heap.
pub fn count_in_heap(pattern: [u8; 8]) -> usize {
    use core::sync::atomic::Ordering::Relaxed;
    heap()
        .windows(8)
        .filter(|w| w.iter().zip(pattern).all(|(a, b)| a.load(Relaxed) == b))
        .count()
}

/// Looks at physical memory no matter who owns it.
/// Reads one byte at a virtual address.
pub fn read_at(address: usize) -> u8 {
    // SAFETY: expected to fault. If it does not, it only reads.
    unsafe { core::ptr::with_exposed_provenance::<u8>(address).read_volatile() }
}

pub fn peek(physical: usize) -> u8 {
    let address = crate::paging::KERNEL_BASE + physical;
    // SAFETY: tests only pass mapped memory that nobody is writing to.
    unsafe { core::ptr::with_exposed_provenance::<u8>(address).read_volatile() }
}

/// Fills the registers with values only this caller uses, computes for a
/// while, and returns whether every value is still there.
pub fn hold_registers(base: usize) -> bool {
    let damage: usize;
    // SAFETY: changes only registers that are declared below or put back.
    unsafe {
        asm!(
            "stp x19, x29, [sp, #-16]!",
            ".irp n,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30",
            "add x\\n, x0, #\\n",
            ".endr",
            "2: subs x1, x1, #1",
            "b.ne 2b",
            ".irp n,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30",
            "sub x\\n, x\\n, x0",
            "sub x\\n, x\\n, #\\n",
            "orr x1, x1, x\\n",
            ".endr",
            "ldp x19, x29, [sp], #16",
            inout("x0") base => _,
            inout("x1") 3_000_000_usize => damage,
            out("x20") _, out("x21") _, out("x22") _, out("x23") _, out("x24") _,
            out("x25") _, out("x26") _, out("x27") _, out("x28") _,
            clobber_abi("C"),
        );
    }
    damage == 0
}
