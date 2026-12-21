//! Checks the state `boot.s` promises, then leaves QEMU (test builds only).
//! Runs before interrupts are turned on.
use crate::arch;
use crate::console::println;

pub fn run() -> ! {
    let checks = [
        ("kernel runs at EL1", arch::current_el() == 1),
        ("interrupts are masked", arch::daif() == 0xf << 6),
        ("floating point is off", (arch::cpacr() >> 20) & 3 == 0),
        ("memory rules are on", arch::sctlr() & 1 == 1),
        ("writable memory never runs", arch::sctlr() & (1 << 19) != 0),
        (
            "programs cannot pause interrupts",
            arch::sctlr() & (1 << 9) == 0,
        ),
        (
            "programs cannot read the clock",
            arch::cntkctl() & 0b11 == 0,
        ),
        ("programs cannot read the counters", arch::pmuserenr() == 0),
        (
            "the kernel sees no program memory",
            arch::ttbr0() == arch::memory::no_program_memory(),
        ),
    ];
    let mut failed = 0;
    for (name, ok) in checks {
        println!("{} {name}", if ok { "ok  " } else { "FAIL" });
        failed += u64::from(!ok);
    }
    arch::qemu::exit(failed)
}
