//! The machine code of the small assembly programs built into the kernel,
//! kept as plain bytes: the kernel copies them into program memory and
//! never runs them itself. Programs written in Rust go through the loader
//! instead (D85).
use core::arch::global_asm;

global_asm!(include_str!("programs.s"));
#[cfg(any(
    feature = "test-programs",
    feature = "test-peek-program",
    feature = "test-shell"
))]
global_asm!(include_str!("hostile.s"));

macro_rules! programs {
    ($($(#[$attr:meta])* $name:ident),* $(,)?) => {$(
        $(#[$attr])*
        pub fn $name() -> &'static [u8] {
            unsafe extern "C" {
                #[link_name = concat!("__program_", stringify!($name), "_start")]
                safe static START: u8;
                #[link_name = concat!("__program_", stringify!($name), "_end")]
                safe static END: u8;
            }
            let start = &raw const START;
            let length = (&raw const END).addr() - start.addr();
            // SAFETY: `programs.s` puts both symbols around the program's
            // bytes, in read-only memory that never changes.
            // Necessary: nothing safe turns two linker symbols into a slice.
            unsafe { core::slice::from_raw_parts(start, length) }
        }
    )*};
}

programs!(hello, intruder, launcher);

#[cfg(feature = "test-programs")]
programs!(
    read_kernel,
    write_kernel,
    run_kernel,
    read_nothing,
    write_code,
    run_data,
    run_stack,
    overflow_stack,
    mask_interrupts,
    read_system_register,
    change_page_tables,
    call_el2,
    call_el3,
    return_to_kernel,
    wait_for_interrupt,
    flush_caches,
    zero_cache_line,
    read_clock,
    read_cycle_counter,
    use_floating_point,
    breakpoint,
    misaligned_jump,
    bad_requests,
    registers,
    greedy,
    spoof,
    snoop,
    fuzz,
    quiet,
    no_tickets,
    parent,
    child_no_print,
    child_print,
    orphan_maker,
    bomb,
    recycler,
);

#[cfg(any(feature = "test-programs", feature = "test-peek-program"))]
programs!(nap);

#[cfg(any(feature = "test-programs", feature = "test-shell"))]
programs!(spin);
