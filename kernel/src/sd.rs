//! Reads blocks from an SD card through the standard SD host controller
//! (D84, D92). Only modern cards (SDHC and SDXC) are read (D93). Every wait
//! checks, lets other threads run, and gives up after a time limit (D91).
//! Everything the card says is checked before it is used (D93).
//!
//! The registers are reached through `Host`, so that the tests can stand in
//! a fake card that misbehaves. There is no way to name the controller's
//! DMA address registers, and no command ever turns DMA on (D84).

#[cfg(test)]
mod tests;

pub const BLOCK: usize = 512;

/// The controller's registers that this driver uses, by offset. The DMA
/// address registers (0x00 and 0x58) are left out on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reg {
    BlockSizeCount = 0x04,
    Argument = 0x08,
    /// Transfer mode in the low half, the command in the high half.
    Command = 0x0c,
    Response0 = 0x10,
    Response1 = 0x14,
    Response2 = 0x18,
    Response3 = 0x1c,
    Data = 0x20,
    Status = 0x24,
    Control0 = 0x28,
    Control1 = 0x2c,
    Interrupt = 0x30,
    InterruptMask = 0x34,
    InterruptEnable = 0x38,
}

/// What the driver needs from the machine.
pub trait Host {
    fn read(&mut self, register: Reg) -> u32;
    fn write(&mut self, register: Reg, value: u32);
    fn now_us(&mut self) -> u64;
    /// Lets other threads run before the next check.
    fn give_way(&mut self);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SdError {
    /// Nothing answered: no card, or a card from before SDHC.
    NoCard,
    /// An old (standard capacity) card, which is refused (D93).
    OldCard,
    /// The card or controller took too long at this step (D91).
    Timeout(Step),
    /// The controller reported an error (its error bits).
    Failed(u32),
    /// The card answered something that makes no sense.
    BadAnswer,
    /// A block past the end of the card.
    OutOfRange,
}

/// Where a time limit ran out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Reset,
    Clock,
    Ready,
    Command,
    PowerUp,
    Data,
}

/// A card that is ready to read. Only `init` makes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Card {
    blocks: u64,
}

impl Card {
    /// How many blocks the card holds.
    #[cfg_attr(test, allow(dead_code))]
    pub fn blocks(&self) -> u64 {
        self.blocks
    }
}

/// Time limits. Generous next to what any working card needs.
const STEP_US: u64 = 100_000;
const POWER_UP_US: u64 = 1_000_000;

// Control 1.
const CLOCK_INTERNAL: u32 = 1;
const CLOCK_STABLE: u32 = 1 << 1;
const CLOCK_CARD: u32 = 1 << 2;
const DATA_TIMEOUT_MAX: u32 = 0xe << 16;
const RESET_ALL: u32 = 1 << 24;
const RESET_LINES: u32 = (1 << 25) | (1 << 26);
// Control 0: bus power on, 3.3 V. 1-bit bus, normal speed.
const POWER_3V3: u32 = 0xf << 8;
// Status.
const COMMAND_BUSY: u32 = 1;
const DATA_BUSY: u32 = 1 << 1;
// Interrupt.
const DONE: u32 = 1;
const TRANSFER_DONE: u32 = 1 << 1;
const READ_READY: u32 = 1 << 5;
const ERROR: u32 = 0xffff_8000;
const COMMAND_TIMEOUT: u32 = 1 << 16;

/// The controller's clock is assumed to be at most this. If it is slower
/// the card just runs slower; it can never be driven too fast.
const BASE_HZ: u32 = 250_000_000;
const IDENTIFY_HZ: u32 = 400_000;
const TRANSFER_HZ: u32 = 25_000_000;

/// Card status bits that mean the command failed.
const R1_ERRORS: u32 = 0xfdf9_0008;
/// The check pattern sent with command 8 and echoed back.
const CHECK: u32 = 0x1aa;
/// Ask for a modern card (HCS) at 3.2 to 3.4 V.
const OCR_REQUEST: u32 = 0x4030_0000;
const OCR_READY: u32 = 1 << 31;
const OCR_MODERN: u32 = 1 << 30;

#[derive(Clone, Copy)]
enum Answer {
    None,
    /// 48 bits, checked by the controller.
    Short,
    /// 48 bits, and the card may hold the data line busy.
    ShortBusy,
    /// 48 bits the controller cannot check (the card's power-up answer).
    ShortUnchecked,
    /// 136 bits.
    Long,
}

impl Answer {
    fn bits(self) -> u32 {
        const CRC: u32 = 1 << 19;
        const INDEX: u32 = 1 << 20;
        match self {
            Answer::None => 0,
            Answer::Long => (0b01 << 16) | CRC,
            Answer::Short => (0b10 << 16) | CRC | INDEX,
            Answer::ShortUnchecked => 0b10 << 16,
            Answer::ShortBusy => (0b11 << 16) | CRC | INDEX,
        }
    }
}

/// Data comes from the card. With bit 0 (DMA) never set (D84).
const READ_ONE_BLOCK: u32 = (1 << 21) | (1 << 4);

/// Resets the controller and gets the card ready to read.
pub fn init(host: &mut impl Host) -> Result<Card, SdError> {
    host.write(Reg::Control1, RESET_ALL);
    wait_until(host, Step::Reset, STEP_US, |h| {
        h.read(Reg::Control1) & RESET_ALL == 0
    })?;
    host.write(Reg::Control0, POWER_3V3);
    set_clock(host, IDENTIFY_HZ)?;
    // Every event is recorded, none raises an interrupt: the driver checks.
    host.write(Reg::InterruptEnable, 0);
    host.write(Reg::InterruptMask, u32::MAX);

    command(host, 0, 0, Answer::None, 0)?;
    match command(host, 8, CHECK, Answer::Short, 0) {
        Ok(r) if r[0] & 0xfff == CHECK => {}
        Ok(_) => return Err(SdError::BadAnswer),
        Err(SdError::Failed(bits)) if bits & COMMAND_TIMEOUT != 0 => {
            return Err(SdError::NoCard);
        }
        Err(e) => return Err(e),
    }
    let start = host.now_us();
    let ocr = loop {
        app_command(host, 0)?;
        let ocr = command(host, 41, OCR_REQUEST, Answer::ShortUnchecked, 0)?[0];
        if ocr & OCR_READY != 0 {
            break ocr;
        }
        if host.now_us().saturating_sub(start) > POWER_UP_US {
            return Err(SdError::Timeout(Step::PowerUp));
        }
        host.give_way();
    };
    if ocr & OCR_MODERN == 0 {
        return Err(SdError::OldCard);
    }
    command(host, 2, 0, Answer::Long, 0)?;
    let address = command(host, 3, 0, Answer::Short, 0)?[0] >> 16;
    if address == 0 {
        return Err(SdError::BadAnswer);
    }
    let blocks = capacity(command(host, 9, address << 16, Answer::Long, 0)?)?;
    command(host, 7, address << 16, Answer::ShortBusy, 0)?;
    wait_until(host, Step::Ready, STEP_US, |h| {
        h.read(Reg::Status) & DATA_BUSY == 0
    })?;
    set_clock(host, TRANSFER_HZ)?;
    Ok(Card { blocks })
}

/// Copies block `block` of the card into `out`.
pub fn read_block(
    host: &mut impl Host,
    card: &Card,
    block: u64,
    out: &mut [u8; BLOCK],
) -> Result<(), SdError> {
    if block >= card.blocks {
        return Err(SdError::OutOfRange);
    }
    let block = u32::try_from(block).map_err(|_| SdError::OutOfRange)?;
    host.write(Reg::BlockSizeCount, (1 << 16) | BLOCK as u32);
    let status = command(host, 17, block, Answer::Short, READ_ONE_BLOCK)?[0];
    if status & R1_ERRORS != 0 {
        return Err(SdError::Failed(status));
    }
    wait_for(host, READ_READY, Step::Data)?;
    for word in out.as_chunks_mut::<4>().0 {
        *word = host.read(Reg::Data).to_le_bytes();
    }
    wait_for(host, TRANSFER_DONE, Step::Data)
}

/// The card's size, from its CSD register. Only the version-2 layout, which
/// every modern card uses, is accepted.
fn capacity(csd: [u32; 4]) -> Result<u64, SdError> {
    // The controller drops the CRC, so every bit sits 8 lower than in the
    // SD specification.
    let version = (csd[3] >> 22) & 0b11;
    if version != 1 {
        return Err(SdError::BadAnswer);
    }
    let size = (csd[1] >> 8) & 0x3f_ffff;
    Ok((u64::from(size) + 1) * 1024)
}

fn app_command(host: &mut impl Host, address: u32) -> Result<(), SdError> {
    let status = command(host, 55, address << 16, Answer::Short, 0)?[0];
    // The card must say it now expects an application command.
    if status & (1 << 5) == 0 {
        return Err(SdError::BadAnswer);
    }
    Ok(())
}

/// Sends a command and returns the card's answer.
fn command(
    host: &mut impl Host,
    index: u32,
    argument: u32,
    answer: Answer,
    transfer: u32,
) -> Result<[u32; 4], SdError> {
    let busy = if transfer != 0 {
        COMMAND_BUSY | DATA_BUSY
    } else {
        COMMAND_BUSY
    };
    wait_until(host, Step::Command, STEP_US, |h| {
        h.read(Reg::Status) & busy == 0
    })?;
    host.write(Reg::Interrupt, u32::MAX);
    host.write(Reg::Argument, argument);
    // WHY: bit 0 would turn DMA on. It is cleared here, whatever the caller
    // passed, and `board::emmc` clears it again (D84).
    let transfer = transfer & !1;
    host.write(Reg::Command, (index << 24) | answer.bits() | transfer);
    wait_for(host, DONE, Step::Command)?;
    Ok([
        host.read(Reg::Response0),
        host.read(Reg::Response1),
        host.read(Reg::Response2),
        host.read(Reg::Response3),
    ])
}

/// Waits for all of `events`, or fails on the first error.
fn wait_for(host: &mut impl Host, events: u32, step: Step) -> Result<(), SdError> {
    let mut failure = None;
    let waited = wait_until(host, step, STEP_US, |h| {
        let seen = h.read(Reg::Interrupt);
        if seen & ERROR != 0 {
            failure = Some(seen);
            return true;
        }
        seen & events == events
    });
    if let Err(e) = waited {
        reset_lines(host);
        return Err(e);
    }
    if let Some(seen) = failure {
        host.write(Reg::Interrupt, seen);
        reset_lines(host);
        return Err(SdError::Failed(seen & ERROR));
    }
    host.write(Reg::Interrupt, events);
    Ok(())
}

/// Clears a failed command and transfer so the next one starts clean.
fn reset_lines(host: &mut impl Host) {
    let control = host.read(Reg::Control1);
    host.write(Reg::Control1, control | RESET_LINES);
    let _ = wait_until(host, Step::Reset, STEP_US, |h| {
        h.read(Reg::Control1) & RESET_LINES == 0
    });
}

fn set_clock(host: &mut impl Host, hz: u32) -> Result<(), SdError> {
    // The card clock is the base clock divided by twice the divisor, which
    // has 10 bits. Rounded up, so the card is never driven too fast.
    let divisor = BASE_HZ.div_ceil(2 * hz).clamp(1, 0x3ff);
    let bits = ((divisor & 0xff) << 8) | ((divisor >> 8) << 6);
    let control = host.read(Reg::Control1) & !(CLOCK_CARD | 0xffc0);
    host.write(Reg::Control1, control);
    let control = control | DATA_TIMEOUT_MAX | bits | CLOCK_INTERNAL;
    host.write(Reg::Control1, control);
    wait_until(host, Step::Clock, STEP_US, |h| {
        h.read(Reg::Control1) & CLOCK_STABLE != 0
    })?;
    host.write(Reg::Control1, control | CLOCK_CARD);
    Ok(())
}

/// Checks `done` until it holds, letting other threads run in between,
/// and gives up after `limit` microseconds (D91).
fn wait_until<H: Host>(
    host: &mut H,
    step: Step,
    limit: u64,
    mut done: impl FnMut(&mut H) -> bool,
) -> Result<(), SdError> {
    let start = host.now_us();
    loop {
        if done(host) {
            return Ok(());
        }
        if host.now_us().saturating_sub(start) > limit {
            return Err(SdError::Timeout(step));
        }
        host.give_way();
    }
}
