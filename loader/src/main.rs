//! The PC's loader (D111): a UEFI program that carries the kernel inside
//! it, puts it in place, and starts it. Signed as one file, the two are
//! covered by one signature (D116).
//!
//! Build it with `MINIOS_KERNEL=<kernel file> cargo build -p loader
//! --target x86_64-unknown-uefi`, or run it with `cargo pc`.
#![cfg_attr(target_os = "uefi", no_std, no_main)]
#![deny(unsafe_code)]

#[path = "../../kernel/src/handover.rs"]
#[forbid(unsafe_code)]
#[cfg_attr(not(test), allow(dead_code))]
mod handover;
#[cfg_attr(not(target_os = "uefi"), allow(dead_code))]
#[forbid(unsafe_code)]
mod plan;

#[cfg(target_os = "uefi")]
#[allow(unsafe_code)]
mod firmware;

#[cfg(target_os = "uefi")]
static KERNEL: &[u8] = include_bytes!(env!(
    "MINIOS_KERNEL",
    "set MINIOS_KERNEL to the kernel file to carry"
));

// The name the firmware looks for; unsafe only in that two such names
// would clash.
#[cfg(target_os = "uefi")]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
extern "efiapi" fn efi_main(
    image: *mut core::ffi::c_void,
    table: *mut firmware::SystemTable,
) -> usize {
    // SAFETY: exactly what the firmware passed us.
    let firmware = unsafe { firmware::Firmware::new(image, table) };
    let why = load(firmware);
    // Only reached if something went wrong; the firmware shows the reason
    // and goes on to its next boot option.
    why.len().max(1)
}

#[cfg(target_os = "uefi")]
fn load(firmware: firmware::Firmware) -> &'static str {
    firmware.say("MiniOS loader");
    let fail = |firmware: &firmware::Firmware, why: &'static str| {
        firmware.say("MiniOS cannot start:");
        firmware.say(why);
        why
    };
    // The jump into the kernel needs this code mapped by the tables below.
    if (load as fn(firmware::Firmware) -> &'static str as usize) >= 1 << 32 {
        return fail(&firmware, "the firmware put the loader above 4 GB");
    }
    let plan = match plan::plan(KERNEL) {
        Ok(plan) => plan,
        Err(why) => return fail(&firmware, why),
    };
    if let Err(why) = firmware.place(&plan, KERNEL) {
        return fail(&firmware, why);
    }
    let Some(tables) = firmware.boot_tables() else {
        return fail(&firmware, "no memory for the page tables");
    };
    firmware.start_kernel(&plan, tables)
}

#[cfg(target_os = "uefi")]
#[panic_handler]
fn on_panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

// Lets `cargo test --workspace` build this crate on the Mac.
#[cfg(not(target_os = "uefi"))]
fn main() {
    eprintln!("this is the PC's loader: run it with `cargo pc`");
}
