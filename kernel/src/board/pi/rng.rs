//! The hardware random number generator.
use super::mmio::Register;

const CONTROL: Register = Register::at(0x3f10_4000);
const STATUS: Register = Register::at(0x3f10_4004);
const DATA: Register = Register::at(0x3f10_4008);

pub fn init() {
    // Throw away the first numbers, which are less random.
    STATUS.write(0x4_0000);
    CONTROL.write(1);
}

/// 64 random bits, or `None` if the generator gives nothing.
pub fn random() -> Option<u64> {
    Some((u64::from(word()?) << 32) | u64::from(word()?))
}

fn word() -> Option<u32> {
    for _ in 0..1_000_000 {
        if STATUS.read() >> 24 != 0 {
            return Some(DATA.read());
        }
    }
    None
}
