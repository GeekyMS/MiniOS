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
    #[cfg(feature = "test-selfcheck")]
    safe static __no_program_memory: u8;

    fn switch_page_tables(physical: usize);
}

const HEAP_SIZE: usize = 1 << 20;
/// `kernel.ld` guarantees the kernel image ends before this.
const IMAGE_LIMIT: usize = 2 * BLOCK;
/// Memory below this is the kernel's and always in its view. Memory above it
/// is for programs, and the kernel sees it only through the window (D68).
pub const PROGRAM_MEMORY: usize = 32 << 20;
const FRAME_COUNT: usize = board::RAM_END / FRAME_SIZE;
/// The one page through which the kernel looks into program memory.
#[cfg(not(feature = "pi4"))]
const WINDOW: usize = 128 << 30;

/// The most threads there can be at once.
pub const THREADS: usize = minios_core::process_table::DEFAULT_MAX_PROCESSES;
/// Thread stacks get their own part of the address space.
const STACKS: usize = 256 << 30;
const STACK_SIZE: usize = 32 << 10;
/// The lower half of each slot is never mapped, as a guard.
const STACK_SLOT: usize = 2 * STACK_SIZE;

// 10 for the kernel, 9 for the thread stacks, 2 for the window.
static TABLES: Tables<21> = Tables::new();
static FRAMES: Frames<FRAME_COUNT> = Frames::new();
#[cfg(not(feature = "pi4"))]
static PROGRAM_FRAMES: Frames<FRAME_COUNT> = Frames::new();
/// Taken while the window is open.
#[cfg(not(feature = "pi4"))]
static WINDOW_IN_USE: super::lock::Lock<()> = super::lock::Lock::new(());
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
    TABLES.map(IMAGE_LIMIT, PROGRAM_MEMORY, Access::Data)?;
    #[cfg(not(feature = "pi4"))]
    TABLES.set_window(WINDOW, None)?;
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

    FRAMES.add(IMAGE_LIMIT, PROGRAM_MEMORY);
    #[cfg(not(feature = "pi4"))]
    PROGRAM_FRAMES.add(PROGRAM_MEMORY, board::RAM_END);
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

#[cfg_attr(feature = "pi4", allow(dead_code))]
pub fn free_frame(frame: Frame) {
    FRAMES.free(frame, |f| contents(f).fill(0));
}

pub fn free_bytes() -> usize {
    FRAMES.free_bytes()
}

/// One frame of program memory. Unlike a `Frame`, it is not in the kernel's
/// view, so the kernel can only reach it through `with_program_frame`.
#[cfg(not(feature = "pi4"))]
#[derive(Debug)]
pub struct ProgramFrame(Frame);

#[cfg(not(feature = "pi4"))]
impl ProgramFrame {
    pub fn address(&self) -> usize {
        self.0.address()
    }
}

/// Shows one frame of program memory to `work`, and only for as long as it
/// runs (D68). Interrupts are paused meanwhile, so keep `work` short.
#[cfg(not(feature = "pi4"))]
pub fn with_program_frame<T>(
    frame: &mut ProgramFrame,
    work: impl FnOnce(&mut [u8; FRAME_SIZE]) -> T,
) -> T {
    through_window(&mut frame.0, work)
}

#[cfg(not(feature = "pi4"))]
fn through_window<T>(frame: &mut Frame, work: impl FnOnce(&mut [u8; FRAME_SIZE]) -> T) -> T {
    let place = KERNEL_BASE + WINDOW;
    // Taking the lock twice stops the kernel, so the window never shows two
    // frames to code that still holds the first.
    WINDOW_IN_USE.with(|_| {
        if TABLES.set_window(WINDOW, Some(frame.address())).is_err() {
            panic!("the program memory window is broken");
        }
        // SAFETY: only makes the new rule visible to the processor.
        // Necessary: there is no other way to wait for that.
        unsafe { asm!("dsb ishst", "isb", options(nostack)) };
        // SAFETY: the window shows exactly this frame until the end of this
        // closure, `frame` is its only owner and is borrowed for as long,
        // and any bytes are a valid `u8` array.
        // Necessary: nothing safe turns an address into memory.
        let result = work(unsafe { &mut *ptr::with_exposed_provenance_mut(place) });
        let _ = TABLES.set_window(WINDOW, None);
        // SAFETY: makes the processor forget the window's old rule.
        // Necessary: only processor instructions can do this.
        unsafe {
            asm!("dsb ishst", "tlbi vaae1, {}", "dsb ish", "isb",
                 in(reg) (place >> 12) & ((1 << 44) - 1), options(nostack));
        }
        result
    })
}

/// A frame of program memory, wiped, or `None` if there is none left.
#[cfg(not(feature = "pi4"))]
pub fn allocate_program_frame() -> Option<ProgramFrame> {
    let wipe = |f: &mut Frame| through_window(f, |bytes| bytes.fill(0));
    PROGRAM_FRAMES.allocate(wipe).map(ProgramFrame)
}

#[cfg(not(feature = "pi4"))]
pub fn free_program_frame(frame: ProgramFrame) {
    PROGRAM_FRAMES.free(frame.0, |f| through_window(f, |bytes| bytes.fill(0)));
}

#[cfg(not(feature = "pi4"))]
pub fn program_free_bytes() -> usize {
    PROGRAM_FRAMES.free_bytes()
}

/// Whether a physical address is program memory, never the kernel's.
#[cfg(not(feature = "pi4"))]
pub fn is_program_memory(physical: usize) -> bool {
    (PROGRAM_MEMORY..board::RAM_END).contains(&physical)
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

pub fn heap_used_bytes() -> usize {
    HEAP.used_bytes()
}

/// Memory given to thread stacks so far. It stays with them (D65).
#[cfg(not(feature = "pi4"))]
static STACK_BYTES: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

#[cfg(not(feature = "pi4"))]
#[cfg_attr(not(feature = "test-programs"), allow(dead_code))]
pub fn stack_bytes() -> usize {
    STACK_BYTES.load(Ordering::Relaxed)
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
            STACK_BYTES.fetch_add(PAGE, Ordering::Relaxed);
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

/// Whether a frame of program memory, in use or not, holds only zeros.
#[cfg(feature = "test-programs")]
pub fn program_frame_is_zero(address: usize) -> bool {
    through_window(&mut Frame::forge(address), |bytes| {
        bytes.iter().all(|&b| b == 0)
    })
}

/// Shows `look` every byte of memory in use: the kernel's data, its heap,
/// the frames it has handed out (thread stacks among them) and every
/// program's memory, until `look` says it found what it wanted. Answers
/// where. Only for the test that typed keys leave no copy behind.
#[cfg(feature = "test-shell")]
pub fn find_in_memory(look: &mut dyn FnMut(u8) -> bool) -> Option<&'static str> {
    // One page at a time, interrupts paused only meanwhile.
    let mut kernel_page = |start: usize| {
        without_interrupts(|| {
            (start..start + PAGE).any(|address| {
                // SAFETY: kernel memory, mapped since boot; only read, one
                // byte at a time, while nothing else runs.
                // Necessary: nothing safe reads memory by its address.
                look(unsafe { ptr::with_exposed_provenance::<u8>(address).read_volatile() })
            })
        })
    };
    let data = ptr::from_ref(&__rodata_end).addr()..ptr::from_ref(&__data_end).addr();
    if data.step_by(PAGE).any(&mut kernel_page) {
        return Some("kernel data");
    }
    let heap = (&raw const __heap_start).addr();
    if (heap..heap + HEAP_SIZE).step_by(PAGE).any(&mut kernel_page) {
        return Some("kernel heap");
    }
    if FRAMES.used().any(|frame| kernel_page(KERNEL_BASE + frame)) {
        return Some("kernel memory");
    }
    let found = PROGRAM_FRAMES.used().any(|frame| {
        through_window(&mut Frame::forge(frame), |bytes| {
            bytes.iter().any(|&b| look(b))
        })
    });
    found.then_some("program memory")
}

/// What the kernel's view of program memory should be: the empty table of
/// `memory.s`, with address-space number 0.
#[cfg(feature = "test-selfcheck")]
pub fn no_program_memory() -> u64 {
    physical(&__no_program_memory) as u64
}
