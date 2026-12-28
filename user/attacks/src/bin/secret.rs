//! Keeps a secret at the start of its extra memory for about 1.5 s, and
//! checks that nobody changed it. Holds no tickets. Exits 0 if it is
//! unchanged, 1 if not.
#![no_std]
#![no_main]

use attacks::raw;

const GROW: u64 = 4;
const SECRET: u64 = 0x5ec2_e7c1_a1d0_0d1e;

minios_user::main!(main);

fn main() -> u64 {
    let Ok((address, _)) = raw(GROW, 1, 0, 0, 0) else {
        return 2;
    };
    let place = core::ptr::with_exposed_provenance_mut::<u64>(address as usize);
    // SAFETY: the page was just added to this program's own memory.
    unsafe { place.write_volatile(SECRET) };
    for _ in 0..30 {
        minios_user::sleep(50);
        // SAFETY: as above.
        if unsafe { place.read_volatile() } != SECRET {
            return 1;
        }
    }
    0
}
