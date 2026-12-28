//! Deliberate misbehaviour, so tests can see the defenses work (test builds
//! only).
#![allow(dead_code)]
use core::arch::asm;

/// Uses a floating-point instruction, which the kernel forbids itself.
pub fn use_floating_point() {
    // SAFETY: expected to fault. If it does not, it only resets the
    // floating-point unit, which this soft-float kernel never uses.
    unsafe { asm!("fninit", options(nomem, nostack)) };
}

/// Destroys the stack pointer, then uses it.
pub fn break_the_stack() -> ! {
    // SAFETY: deliberately not sound: it must fault on the first access and
    // never continue.
    unsafe {
        asm!(
            "mov rsp, 0x90000000",
            "push 0",
            "jmp __park",
            options(noreturn)
        );
    }
}

/// Fills the registers an interrupt handler may use, sits through several
/// interrupts, and returns whether every value is still there.
pub fn registers_survive_interrupts() -> bool {
    let damage: u64;
    // SAFETY: changes only registers that are declared below or put back.
    unsafe {
        asm!(
            "push rbx",
            "push rbp",
            "mov rax, 1000", "mov rbx, 1001", "mov rcx, 1002", "mov rdx, 1003",
            "mov rsi, 1004", "mov rdi, 1005", "mov rbp, 1006", "mov r8, 1008",
            "mov r9, 1009", "mov r10, 1010", "mov r11, 1011", "mov r12, 1012",
            "mov r13, 1013", "mov r14, 1014", "mov r15, 1015",
            ".rept 10",
            "hlt",
            ".endr",
            "sub rax, 1000", "sub rbx, 1001", "sub rcx, 1002", "sub rdx, 1003",
            "sub rsi, 1004", "sub rdi, 1005", "sub rbp, 1006", "sub r8, 1008",
            "sub r9, 1009", "sub r10, 1010", "sub r11, 1011", "sub r12, 1012",
            "sub r13, 1013", "sub r14, 1014", "sub r15, 1015",
            "or rax, rbx", "or rax, rcx", "or rax, rdx", "or rax, rsi", "or rax, rdi",
            "or rax, rbp", "or rax, r8", "or rax, r9", "or rax, r10", "or rax, r11",
            "or rax, r12", "or rax, r13", "or rax, r14", "or rax, r15",
            "pop rbp",
            "pop rbx",
            out("rax") damage,
            out("r12") _, out("r13") _, out("r14") _, out("r15") _,
            clobber_abi("C"),
        );
    }
    damage == 0
}

/// Fills the registers with values only this caller uses, computes for a
/// while, and returns whether every value is still there.
pub fn hold_registers(base: usize) -> bool {
    let damage: usize;
    // SAFETY: changes only registers that are declared below or put back.
    unsafe {
        asm!(
            "push rbx",
            "push rbp",
            "lea rbx, [rax + 1]", "lea rdx, [rax + 3]", "lea rsi, [rax + 4]",
            "lea rdi, [rax + 5]", "lea rbp, [rax + 6]", "lea r8, [rax + 8]",
            "lea r9, [rax + 9]", "lea r10, [rax + 10]", "lea r11, [rax + 11]",
            "lea r12, [rax + 12]", "lea r13, [rax + 13]", "lea r14, [rax + 14]",
            "lea r15, [rax + 15]",
            "2: dec rcx",
            "jnz 2b",
            "sub rbx, rax", "sub rdx, rax", "sub rsi, rax", "sub rdi, rax",
            "sub rbp, rax", "sub r8, rax", "sub r9, rax", "sub r10, rax",
            "sub r11, rax", "sub r12, rax", "sub r13, rax", "sub r14, rax",
            "sub r15, rax",
            "sub rbx, 1", "sub rdx, 3", "sub rsi, 4", "sub rdi, 5", "sub rbp, 6",
            "sub r8, 8", "sub r9, 9", "sub r10, 10", "sub r11, 11", "sub r12, 12",
            "sub r13, 13", "sub r14, 14", "sub r15, 15",
            "or rcx, rbx", "or rcx, rdx", "or rcx, rsi", "or rcx, rdi", "or rcx, rbp",
            "or rcx, r8", "or rcx, r9", "or rcx, r10", "or rcx, r11", "or rcx, r12",
            "or rcx, r13", "or rcx, r14", "or rcx, r15",
            "pop rbp",
            "pop rbx",
            inout("rax") base => _,
            inout("rcx") 3_000_000_usize => damage,
            out("r12") _, out("r13") _, out("r14") _, out("r15") _,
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
    let data = alloc::boxed::Box::new(0xc3_u32);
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

/// Reads one byte at a virtual address.
pub fn read_at(address: usize) -> u8 {
    // SAFETY: expected to fault. If it does not, it only reads.
    unsafe { core::ptr::with_exposed_provenance::<u8>(address).read_volatile() }
}

/// Looks at physical memory no matter who owns it.
pub fn peek(physical: usize) -> u8 {
    let address = crate::paging::KERNEL_BASE + physical;
    // SAFETY: tests only pass mapped memory that nobody is writing to.
    unsafe { core::ptr::with_exposed_provenance::<u8>(address).read_volatile() }
}
