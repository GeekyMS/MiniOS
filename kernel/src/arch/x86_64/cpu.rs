//! What this processor can do, and switching on its protections (D115).
use core::arch::asm;

fn cpuid(leaf: u32) -> [u32; 4] {
    let (a, b, c, d): (u32, u32, u32, u32);
    // SAFETY: only reads what the processor says about itself. rbx is
    // LLVM's, so it is put back.
    unsafe {
        asm!(
            "mov {b:r}, rbx",
            "cpuid",
            "xchg {b:r}, rbx",
            b = out(reg) b,
            inout("eax") leaf => a,
            inout("ecx") 0 => c,
            out("edx") d,
            options(nomem, nostack, preserves_flags),
        );
    }
    [a, b, c, d]
}

fn read_msr(number: u32) -> u64 {
    let (low, high): (u32, u32);
    // SAFETY: only reads; the numbers used here exist on every 64-bit PC.
    unsafe {
        asm!("rdmsr", in("ecx") number, out("eax") low, out("edx") high,
             options(nomem, nostack, preserves_flags));
    }
    (u64::from(high) << 32) | u64::from(low)
}

macro_rules! control_register {
    ($read:ident, $write:ident, $reg:literal) => {
        fn $read() -> u64 {
            let value: u64;
            // SAFETY: reading a control register has no side effects.
            unsafe {
                asm!(concat!("mov {}, ", $reg), out(reg) value,
                     options(nomem, nostack, preserves_flags));
            }
            value
        }

        fn $write(value: u64) {
            // SAFETY: `protect` only adds protections and turns off
            // features the kernel does not use, after checking the
            // processor has them.
            unsafe {
                asm!(concat!("mov ", $reg, ", {}"), in(reg) value,
                     options(nostack, preserves_flags));
            }
        }
    };
}

control_register!(cr0, set_cr0, "cr0");
control_register!(cr4, set_cr4, "cr4");

const EFER: u32 = 0xc000_0080;
const APIC_BASE: u32 = 0x1b;

/// CR0: the kernel may not write to read-only pages either.
const WRITE_PROTECT: u64 = 1 << 16;
/// CR0: floating-point instructions stop the program that uses them (D44).
const NO_FLOATING_POINT: u64 = 1 << 2;
const FLOATING_POINT_ERRORS_INTERNAL: u64 = 1 << 5;
/// CR4 bits.
const PROGRAMS_CANNOT_READ_THE_CLOCK: u64 = 1 << 2;
const GLOBAL_PAGES: u64 = 1 << 7;
const PROGRAMS_CAN_READ_COUNTERS: u64 = 1 << 8;
const SSE: u64 = (1 << 9) | (1 << 10);
const UMIP: u64 = 1 << 11;
const FS_GS_BASE: u64 = 1 << 16;
const XSAVE: u64 = 1 << 18;
const SMEP: u64 = 1 << 20;
const SMAP: u64 = 1 << 21;
const PROTECTION_KEYS: u64 = 1 << 22;
/// EFER: the no-run bit in page tables works.
const NO_RUN: u64 = 1 << 11;

struct Has {
    no_run: bool,
    smep: bool,
    smap: bool,
    umip: bool,
    random: bool,
    apic: bool,
}

fn has() -> Has {
    let [_, _, basic_c, basic_d] = cpuid(1);
    let [_, more_b, more_c, _] = cpuid(7);
    let [_, _, _, extended_d] = cpuid(0x8000_0001);
    Has {
        no_run: extended_d & (1 << 20) != 0,
        smep: more_b & (1 << 7) != 0,
        smap: more_b & (1 << 20) != 0,
        umip: more_c & (1 << 2) != 0,
        random: basic_c & (1 << 30) != 0,
        apic: basic_d & (1 << 9) != 0,
    }
}

/// Refuses a processor without the protections MiniOS relies on, and turns
/// them on (D115). Return-address protection (CET) is not used yet: no
/// machine we can test on has it.
pub fn protect() -> Result<(), &'static str> {
    let has = has();
    if !has.no_run {
        return Err("it cannot stop data from running as code (no NX)");
    }
    if !has.smep {
        return Err("it cannot stop the kernel from running program code (no SMEP)");
    }
    if !has.smap {
        return Err("it cannot stop the kernel from touching program memory (no SMAP)");
    }
    if !has.random {
        return Err("it has no hardware random numbers (no RDRAND)");
    }
    if !has.apic {
        return Err("it has no interrupt controller (no APIC)");
    }
    let apic = read_msr(APIC_BASE);
    if apic & (1 << 10) != 0 {
        return Err("its interrupt controller is in a mode MiniOS does not support (x2APIC)");
    }
    if apic & 0xf_ffff_f000 != 0xfee0_0000 {
        return Err("its interrupt controller is not at the usual address");
    }
    if read_msr(EFER) & NO_RUN == 0 {
        set_efer_no_run();
    }
    set_cr0((cr0() | WRITE_PROTECT | NO_FLOATING_POINT | FLOATING_POINT_ERRORS_INTERNAL) & !0b1010);
    let umip = if has.umip { UMIP } else { 0 };
    let on = PROGRAMS_CANNOT_READ_THE_CLOCK | SMEP | SMAP | umip;
    // No global pages (D121): every switch to a program's tables must make
    // the processor forget the kernel's.
    let off =
        GLOBAL_PAGES | PROGRAMS_CAN_READ_COUNTERS | SSE | FS_GS_BASE | XSAVE | PROTECTION_KEYS;
    set_cr4((cr4() | on) & !off);
    Ok(())
}

fn set_efer_no_run() {
    let value = read_msr(EFER) | NO_RUN;
    // SAFETY: only makes the no-run bit in page tables count.
    unsafe {
        asm!("wrmsr", in("ecx") EFER, in("eax") value as u32, in("edx") (value >> 32) as u32,
             options(nomem, nostack, preserves_flags));
    }
}

/// 64 random bits from the processor, or `None` if it has none to give.
pub fn random() -> Option<u64> {
    (0..10).find_map(|_| {
        let (value, ok): (u64, u8);
        // SAFETY: only asks for a random number; `protect` checked that
        // the instruction exists.
        unsafe {
            asm!("rdrand {}", "setc {}", out(reg) value, out(reg_byte) ok,
                 options(nomem, nostack));
        }
        (ok != 0).then_some(value)
    })
}

#[cfg(feature = "test-selfcheck")]
pub fn promised_state() -> alloc::vec::Vec<(&'static str, bool)> {
    let (cr0, cr4) = (cr0(), cr4());
    alloc::vec![
        ("memory rules are on", cr0 & (1 << 31) != 0),
        (
            "the kernel cannot write read-only memory",
            cr0 & WRITE_PROTECT != 0
        ),
        (
            "floating point is off",
            cr0 & NO_FLOATING_POINT != 0 && cr4 & SSE == 0
        ),
        ("data never runs", read_msr(EFER) & NO_RUN != 0),
        ("the kernel cannot run program code", cr4 & SMEP != 0),
        ("the kernel cannot touch program memory", cr4 & SMAP != 0),
        (
            "programs cannot read the clock or the counters",
            cr4 & PROGRAMS_CANNOT_READ_THE_CLOCK != 0 && cr4 & PROGRAMS_CAN_READ_COUNTERS == 0
        ),
        (
            "programs cannot read where the kernel's tables are",
            !has().umip || cr4 & UMIP != 0
        ),
        (
            "nothing of the kernel is kept when a program's tables come in",
            cr4 & GLOBAL_PAGES == 0
        ),
    ]
}
