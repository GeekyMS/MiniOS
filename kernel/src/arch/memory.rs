//! Turns the decisions of `frames`, `heap` and `paging` into real memory.
use core::alloc::{GlobalAlloc, Layout};
use core::arch::global_asm;
use core::ptr;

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

static TABLES: Tables<10> = Tables::new();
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
    [&__data_end, &__stack_end, &__crash_stack_end, &__heap_end]
        .iter()
        .any(|end| (physical(end)..physical(end) + PAGE).contains(&address))
}

/// What is in a frame. Only its owner can ask.
#[cfg_attr(not(feature = "test-memory"), allow(dead_code))]
pub fn contents(frame: &mut Frame) -> &mut [u8; FRAME_SIZE] {
    let address = KERNEL_BASE + frame.address();
    // SAFETY: `frame` is the only handle to this memory and is borrowed for
    // as long as the result. `init` mapped all frames, and any bytes are a
    // valid `u8` array.
    // Necessary: nothing safe turns an address into memory.
    unsafe { &mut *ptr::with_exposed_provenance_mut(address) }
}

#[cfg_attr(not(feature = "test-memory"), allow(dead_code))]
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

struct KernelHeap;

#[global_allocator]
static ALLOCATOR: KernelHeap = KernelHeap;

// SAFETY: `Heap` hands out blocks that do not overlap, are big enough and
// aligned, and lie within the heap area, which is used for nothing else.
// Necessary: Rust requires `unsafe` for anything that provides `Box`, `Vec`
// and `BTreeMap`, which the scheduler core is built on.
unsafe impl GlobalAlloc for KernelHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        match HEAP.allocate(layout.size(), layout.align()) {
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
        if HEAP.free(offset, layout.size(), wipe).is_err() {
            panic!("freed kernel memory that was not in use");
        }
    }
}

#[cfg(feature = "qemu-test")]
pub fn heap_area() -> (*const u8, usize) {
    (&raw const __heap_start, HEAP_SIZE)
}
