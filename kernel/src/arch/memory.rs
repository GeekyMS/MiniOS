//! Turns the decisions of `frames`, `heap` and `paging` into real memory.
use core::alloc::{GlobalAlloc, Layout};
#[cfg(not(feature = "pi4"))]
use core::arch::asm;
use core::arch::global_asm;
use core::ptr;
#[cfg(not(feature = "pi4"))]
use core::sync::atomic::{AtomicBool, Ordering};

use super::lock::without_interrupts;
use crate::board;
use crate::frames::{FRAME_SIZE, Frame, Frames};
use crate::heap::{Heap, UNIT};
use crate::paging::{Access, BLOCK, KERNEL_BASE, MapError, PAGE, Tables};

global_asm!(include_str!("memory.s"));

// Defined in kernel.ld. Only their addresses mean anything.
unsafe extern "C" {
    safe static __text_start: u8;
    safe static __text_end: u8;
    safe static __rodata_end: u8;
    safe static __data_end: u8;
    safe static __stack_start: u8;
    safe static __stack_end: u8;
    safe static __crash_stack_start: u8;
    safe static __crash_stack_end: u8;
    safe static __heap_start: u8;
    safe static __heap_end: u8;

    fn switch_page_tables(physical: usize);
}

const HEAP_SIZE: usize = 1 << 20;
/// `kernel.ld` guarantees the kernel image ends before this.
const IMAGE_LIMIT: usize = 2 * BLOCK;
const FRAME_COUNT: usize = board::RAM_END / FRAME_SIZE;

/// The most threads there can be at once.
pub const THREADS: usize = minios_core::process_table::DEFAULT_MAX_PROCESSES;
/// Thread stacks get their own part of the address space.
const STACKS: usize = 256 << 30;
const STACK_SIZE: usize = 32 << 10;
/// The lower half of each slot is never mapped, as a guard.
const STACK_SLOT: usize = 2 * STACK_SIZE;

// 10 for the kernel, 9 for the thread stacks.
static TABLES: Tables<19> = Tables::new();
static FRAMES: Frames<FRAME_COUNT> = Frames::new();
static HEAP: Heap<{ HEAP_SIZE / UNIT }> = Heap::new();

fn physical(symbol: &'static u8) -> usize {
    ptr::from_ref(symbol).addr() - KERNEL_BASE
}

/// Sets up the kernel's memory rules and switches to them. Until this is
/// done there is no serial port to report anything on.
pub fn init() -> Result<(), MapError> {
    let map = |from, to, access| TABLES.map(physical(from), physical(to), access);
    map(&__text_start, &__text_end, Access::Code)?;
    map(&__text_end, &__rodata_end, Access::ReadOnly)?;
    map(&__rodata_end, &__data_end, Access::Data)?;
    map(&__stack_start, &__stack_end, Access::Data)?;
    map(&__crash_stack_start, &__crash_stack_end, Access::Data)?;
    map(&__heap_start, &__heap_end, Access::Data)?;
    TABLES.map(IMAGE_LIMIT, board::RAM_END, Access::Data)?;
    // Only the devices we use. The rest, such as the DMA controller and the
    // GPU, are out of reach even for the kernel (D38).
    for &page in board::DEVICE_PAGES {
        TABLES.map(page, page + PAGE, Access::Device)?;
    }
    #[cfg(feature = "test-cores")]
    TABLES.map(0, PAGE, Access::Data)?;

    // SAFETY: the new tables map everything the kernel uses at the address
    // it already has, with the access it needs.
    // Necessary: only processor instructions can do this.
    unsafe { switch_page_tables(TABLES.physical()) };

    FRAMES.add(IMAGE_LIMIT, board::RAM_END);
    Ok(())
}

/// Checks the rules now in force.
pub fn audit() -> Result<(), &'static str> {
    TABLES.audit()
}

/// Whether an address is in one of the gaps around the stacks and heap.
pub fn is_guard_page(address: usize) -> bool {
    let address = address.wrapping_sub(KERNEL_BASE);
    if (STACKS..STACKS + THREADS * STACK_SLOT).contains(&address) {
        return address % STACK_SLOT < STACK_SIZE;
    }
    [&__data_end, &__stack_end, &__crash_stack_end, &__heap_end]
        .iter()
        .any(|end| (physical(end)..physical(end) + PAGE).contains(&address))
}

/// What is in a frame. Only its owner can ask.
#[cfg_attr(feature = "pi4", allow(dead_code))]
pub fn contents(frame: &mut Frame) -> &mut [u8; FRAME_SIZE] {
    let address = KERNEL_BASE + frame.address();
    // SAFETY: `frame` is the only handle to this memory and is borrowed for
    // as long as the result. `init` mapped all frames, and any bytes are a
    // valid `u8` array.
    // Necessary: nothing safe turns an address into memory.
    unsafe { &mut *ptr::with_exposed_provenance_mut(address) }
}

#[cfg_attr(feature = "pi4", allow(dead_code))]
pub fn allocate_frame() -> Option<Frame> {
    FRAMES.allocate(|f| contents(f).fill(0))
}

#[cfg_attr(not(feature = "test-memory"), allow(dead_code))]
pub fn free_frame(frame: Frame) {
    FRAMES.free(frame, |f| contents(f).fill(0));
}

pub fn free_bytes() -> usize {
    FRAMES.free_bytes()
}

pub fn heap_used_bytes() -> usize {
    HEAP.used_bytes()
}

/// The stack of one thread slot. Memory is added the first time the slot is
/// used and stays with it.
#[cfg(not(feature = "pi4"))]
pub struct Stack {
    slot: usize,
    mapped: usize,
}

#[cfg(not(feature = "pi4"))]
impl Stack {
    /// All of them. Works once, so that no stack ever has two owners.
    pub fn take_all() -> Option<[Self; THREADS]> {
        static TAKEN: AtomicBool = AtomicBool::new(false);
        let first = !TAKEN.swap(true, Ordering::Relaxed);
        first.then(|| core::array::from_fn(|slot| Self { slot, mapped: 0 }))
    }

    fn bottom(&self) -> usize {
        STACKS + self.slot * STACK_SLOT + STACK_SIZE
    }

    pub fn top(&self) -> usize {
        KERNEL_BASE + self.bottom() + STACK_SIZE
    }

    /// The stack's memory, or `None` if there is not enough. Only for a
    /// stack no thread is running on.
    pub fn memory(&mut self) -> Option<&mut [usize; STACK_SIZE / size_of::<usize>()]> {
        while self.mapped < STACK_SIZE {
            // The frame is never given back, so it has no other use.
            let frame = allocate_frame()?.address();
            TABLES
                .map_at(
                    self.bottom() + self.mapped,
                    frame,
                    frame + PAGE,
                    Access::Data,
                )
                .ok()?;
            self.mapped += PAGE;
        }
        // SAFETY: only makes the new rules visible to the processor.
        // Necessary: there is no other way to wait for that.
        unsafe { asm!("dsb ishst", "isb", options(nostack)) };
        // SAFETY: just mapped, aligned, and borrowed from its only owner.
        // Necessary: nothing safe turns an address into memory.
        Some(unsafe { &mut *ptr::with_exposed_provenance_mut(KERNEL_BASE + self.bottom()) })
    }
}

struct KernelHeap;

#[global_allocator]
static ALLOCATOR: KernelHeap = KernelHeap;

// SAFETY: `Heap` hands out blocks that do not overlap, are big enough and
// aligned, and lie within the heap area, which is used for nothing else.
// Necessary: Rust requires `unsafe` for anything that provides `Box`, `Vec`
// and `BTreeMap`, which the scheduler core is built on.
unsafe impl GlobalAlloc for KernelHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        match without_interrupts(|| HEAP.allocate(layout.size(), layout.align())) {
            Some(offset) => (&raw const __heap_start).cast_mut().wrapping_add(offset),
            None => ptr::null_mut(),
        }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        let offset = block.addr().wrapping_sub((&raw const __heap_start).addr());
        let wipe = |len| {
            // SAFETY: `Heap` has checked that this is one whole block, and
            // its owner has just given it up.
            unsafe { block.write_bytes(0, len) }
        };
        if without_interrupts(|| HEAP.free(offset, layout.size(), wipe)).is_err() {
            panic!("freed kernel memory that was not in use");
        }
    }
}

#[cfg(feature = "qemu-test")]
pub fn heap_area() -> (*const u8, usize) {
    (&raw const __heap_start, HEAP_SIZE)
}
