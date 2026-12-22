//! Attacks the SD card's disk ticket directly (D90). Holds ticket 0, the
//! card's data section, and ticket 1, the memory disk. Two copies run at
//! once, so the card is shared. Exits with the number of the first check
//! that fails, or 0.
#![no_std]
#![no_main]

use attacks::{Checks, raw};
use minios_user::{self as sys, BAD_ADDRESS, BLOCK, NO_SUCH_TICKET, TOO_BIG};

const CARD: u64 = 0;
const MEMORY: u64 = 1;
const READ_BLOCK: u64 = 11;
/// The demo card's data section is 2048 blocks (`minios_fat::make`).
const SECTION: u64 = 2048;

minios_user::main!(main);

fn main() -> u64 {
    match attack() {
        Ok(()) => 0,
        Err(check) => check,
    }
}

fn attack() -> Result<(), u64> {
    let mut c = Checks(0);
    let mut block = [0; BLOCK];

    // The section, and nothing but the section: its block 0 is its own FAT32
    // start, not the card's partition table.
    c.expect(sys::read_block(CARD, 0, &mut block) == Ok(SECTION))?;
    c.expect(&block[82..90] == b"FAT32   " && block[510..] == [0x55, 0xaa])?;
    c.expect(sys::read_block(CARD, SECTION - 1, &mut block).is_ok())?;
    // Past its end, and numbers that would wrap round to the boot section
    // if the kernel added without checking.
    for past in [
        SECTION,
        SECTION + 1,
        u64::MAX - 2047,
        u64::from(u32::MAX),
        1 << 32,
        u64::MAX,
    ] {
        c.expect(sys::read_block(CARD, past, &mut block) == Err(TOO_BIG))?;
    }

    // Bad places to put the block: not its memory, or its own code.
    let code = (main as fn() -> u64) as usize as u64;
    for address in [0, 0x10, u64::MAX - 4, 0xffff_0000_0000_0000, code] {
        c.expect(raw(READ_BLOCK, CARD, 0, address, 0) == Err(BAD_ADDRESS))?;
    }
    c.expect(raw(READ_BLOCK, 7, 0, block.as_mut_ptr() as u64, 0) == Err(NO_SUCH_TICKET))?;

    // Many reads while the other copy reads too: every one arrives, and the
    // same block always reads the same.
    let mut first = [0; BLOCK];
    c.expect(sys::read_block(CARD, 0, &mut first).is_ok())?;
    for i in 0..200 {
        c.expect(sys::read_block(CARD, (i * 37) % SECTION, &mut block).is_ok())?;
        c.expect(sys::read_block(CARD, 0, &mut block).is_ok() && block == first)?;
    }

    // The memory disk ticket reads the memory disk, unaffected.
    c.expect(sys::read_block(MEMORY, 0, &mut block) == Ok(2048))?;
    c.expect(&block[82..90] == b"FAT32   ")?;
    Ok(())
}
