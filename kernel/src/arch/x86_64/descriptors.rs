//! The task state and the interrupt table: where the processor goes on an
//! exception or interrupt, and which stack it uses.
use core::arch::asm;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

// All in the door (D121): the processor reads them while a program runs.
unsafe extern "C" {
    /// The segments, in `user.s`. Entries 5 and 6 are the task state's.
    safe static __gdt: [AtomicU64; 7];
    /// The 64-bit task state: 104 bytes. Here it only says which stacks to
    /// use.
    safe static __task_state: [AtomicU32; 26];
    /// 256 entries of 16 bytes.
    safe static __interrupt_table: [AtomicU64; 512];
    safe static __door_stack_end: u8;
    safe static __alarm_stack_end: u8;
    /// Pairs of (vector, entry address), in `vectors.s`.
    safe static __vector_table: [u64; 78];
    safe static __vector_other_entry: u64;
}

const KERNEL_CODE: u64 = 0x08;
const TASK_STATE: u16 = 0x28;
/// Faults that may come with a broken stack get a stack of their own: a
/// hardware alarm, a fault while handling a fault, a memory error.
const OWN_STACK: [u64; 3] = [2, 8, 18];
/// The one entry programs may call: their requests (D120).
pub const REQUEST: u64 = 128;

fn set_u64(words: &[AtomicU32], at: usize, value: u64) {
    if let [low, high] = &words[at..at + 2] {
        low.store(value as u32, Ordering::Relaxed);
        high.store((value >> 32) as u32, Ordering::Relaxed);
    }
}

/// Sets up the task state and the interrupt table and tells the processor.
pub fn init() {
    // The stack the processor switches to when a program stops (bytes 4
    // to 11), and the one for alarms, in the first spare-stack slot (bytes
    // 36 to 43). No bitmap of I/O ports: its start, in the last two bytes,
    // is past the end, so programs can reach none.
    let task = &__task_state;
    set_u64(task, 1, (&raw const __door_stack_end).addr() as u64);
    set_u64(task, 9, (&raw const __alarm_stack_end).addr() as u64);
    task[25].store(104 << 16, Ordering::Relaxed);

    let base = (&raw const __task_state).addr() as u64;
    let limit = 103u64;
    let low = (limit & 0xffff)
        | ((base & 0xff_ffff) << 16)
        | (0x89 << 40)
        | (((limit >> 16) & 0xf) << 48)
        | (((base >> 24) & 0xff) << 56);
    __gdt[5].store(low, Ordering::Relaxed);
    __gdt[6].store(base >> 32, Ordering::Relaxed);

    let other = __vector_other_entry;
    for vector in 0..256 {
        let entry = __vector_table
            .as_chunks::<2>()
            .0
            .iter()
            .find(|[number, _]| *number == vector)
            .map_or(other, |[_, entry]| *entry);
        let stack = u64::from(OWN_STACK.contains(&vector));
        // Present, interrupts off while handling it, and callable by the
        // kernel only, except for requests. A program calling any other
        // entry, breakpoints included, gets a protection fault.
        let kind = if vector == REQUEST { 0xee } else { 0x8e };
        let low = (entry & 0xffff)
            | (KERNEL_CODE << 16)
            | (stack << 32)
            | (kind << 40)
            | (((entry >> 16) & 0xffff) << 48);
        let index = vector as usize * 2;
        __interrupt_table[index].store(low, Ordering::Relaxed);
        __interrupt_table[index + 1].store(entry >> 32, Ordering::Relaxed);
    }

    let pointer = |base: usize, size: usize| {
        let mut bytes = [0u8; 10];
        bytes[..2].copy_from_slice(&((size - 1) as u16).to_le_bytes());
        bytes[2..].copy_from_slice(&(base as u64).to_le_bytes());
        bytes
    };
    let table = pointer((&raw const __interrupt_table).addr(), 4096);
    // SAFETY: the task state and the table are complete, never move, and
    // every entry points at code in `vectors.s`.
    // Necessary: only processor instructions can do this.
    unsafe {
        asm!("ltr {:x}", in(reg) TASK_STATE, options(nostack, preserves_flags));
        asm!("lidt [{}]", in(reg) table.as_ptr(), options(nostack, preserves_flags));
    }
}
