//! The Pi 3's standard SD controller, EMMC (D92). Only register access and
//! pin routing live here; the driver itself is `crate::sd`, without
//! `unsafe`.
use super::chosen::PERIPHERALS;
use super::mmio::Register;
use crate::sd::Reg;

const EMMC: usize = PERIPHERALS + 0x30_0000;
const GPFSEL4: Register = Register::at(PERIPHERALS + 0x20_0010);
const GPFSEL5: Register = Register::at(PERIPHERALS + 0x20_0014);
const GPPUD: Register = Register::at(PERIPHERALS + 0x20_0094);
const GPPUDCLK1: Register = Register::at(PERIPHERALS + 0x20_009c);

/// Connects the card slot (pins 48 to 53) to EMMC (function ALT3), with
/// pull-ups on the command and data lines.
pub fn route_pins() {
    const ALT3: u32 = 0b111;
    let low = GPFSEL4.read() & !(0o77 << 24);
    GPFSEL4.write(low | (ALT3 << 24) | (ALT3 << 27));
    let high = GPFSEL5.read() & !0o7777;
    GPFSEL5.write(high | ALT3 | (ALT3 << 3) | (ALT3 << 6) | (ALT3 << 9));
    // The delays (at least 150 cycles) are the hardware's.
    GPPUD.write(2);
    pause();
    GPPUDCLK1.write(0b11111 << 17);
    pause();
    GPPUD.write(0);
    GPPUDCLK1.write(0);
}

fn pause() {
    for _ in 0..200 {
        GPPUD.read();
    }
}

fn register(r: Reg) -> Register {
    Register::at(EMMC + r as usize)
}

pub fn read(r: Reg) -> u32 {
    register(r).read()
}

pub fn write(r: Reg, value: u32) {
    // WHY: bit 0 of the transfer mode turns DMA on, which could write
    // anywhere in memory (D38, D84). Never set, whatever the driver asks.
    // The DMA address registers have no `Reg` name, so cannot be written.
    let value = if r == Reg::Command { value & !1 } else { value };
    register(r).write(value);
}
