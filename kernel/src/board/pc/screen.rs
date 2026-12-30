//! The PC's screen, as the firmware set it up (D112): memory where each
//! pixel is 32 bits. Mapped for the kernel only; no program ever gets it
//! (D123).
use super::mmio::Register;
use crate::arch::lock::Lock;
use crate::arch::memory;
use crate::font;
use crate::handover::Screen;
use crate::screen::{Surface, Text};

/// Light grey on black, the same in either pixel layout.
const LETTER: u32 = 0x00c0_c0c0;
const BACKGROUND: u32 = 0;

struct Pixels {
    base: usize,
    width: usize,
    height: usize,
    stride: usize,
}

impl Pixels {
    /// Where the run of `count` pixels from `x` on row `y` starts, if all
    /// of it is on the screen.
    // WHY: checked here, once per run, for every read and write: nothing
    // outside the screen's own memory can be reached through it. Once per
    // run and not per pixel, because scrolling touches every pixel.
    fn run(&self, x: usize, y: usize, count: usize) -> Option<usize> {
        (y < self.height && x.checked_add(count)? <= self.width)
            .then(|| self.base + (y * self.stride + x) * 4)
    }

    /// Fills rows `from` to `to` (not included) with the background.
    fn clear(&self, from: usize, to: usize) {
        for y in from..to {
            if let Some(start) = self.run(0, y, self.width) {
                for x in 0..self.width {
                    Register::at(start + x * 4).write(BACKGROUND);
                }
            }
        }
    }
}

impl Surface for Pixels {
    fn draw(&mut self, column: usize, row: usize, byte: u8) {
        let cell = font::cell(byte);
        for (y, bits) in cell.iter().enumerate() {
            let y = row * font::HEIGHT + y;
            if let Some(start) = self.run(column * font::WIDTH, y, font::WIDTH) {
                for x in 0..font::WIDTH {
                    let on = bits & (0x80 >> x) != 0;
                    Register::at(start + x * 4).write(if on { LETTER } else { BACKGROUND });
                }
            }
        }
    }

    // WHY: the cursor turns the pixels of `_` around, letter to background
    // and back, so the screen needs no copy of what lies under it (D124).
    fn flip_cursor(&mut self, column: usize, row: usize) {
        let cursor = font::cell(b'_');
        for (y, bits) in cursor.iter().enumerate() {
            let y = row * font::HEIGHT + y;
            let Some(start) = self.run(column * font::WIDTH, y, font::WIDTH) else {
                continue;
            };
            for x in (0..font::WIDTH).filter(|x| bits & (0x80 >> x) != 0) {
                let pixel = Register::at(start + x * 4);
                let flipped = if pixel.read() == LETTER {
                    BACKGROUND
                } else {
                    LETTER
                };
                pixel.write(flipped);
            }
        }
    }

    // WHY: moves the pixels themselves, read back from the screen: no
    // copy of the text is kept anywhere else (D124).
    fn scroll(&mut self, rows: usize) {
        let gone = (rows * font::HEIGHT).min(self.height);
        for y in 0..self.height - gone {
            let (Some(to), Some(from)) = (
                self.run(0, y, self.width),
                self.run(0, y + gone, self.width),
            ) else {
                continue;
            };
            for x in 0..self.width {
                Register::at(to + x * 4).write(Register::at(from + x * 4).read());
            }
        }
        self.clear(self.height - gone, self.height);
    }
}

static SCREEN: Lock<Option<(Text, Pixels)>> = Lock::new(None);

/// Takes over the screen the loader found, if it can be trusted, and
/// clears it. Says why not otherwise.
pub fn init(screen: Screen) -> Result<(usize, usize), &'static str> {
    let (start, end) = screen.memory()?.ok_or("the firmware set none up")?;
    let (start, end) = (start as usize, end as usize);
    // WHY: memory programs get, or the kernel's own, must never come into
    // view as the screen.
    if start < super::RAM_END {
        return Err("its memory is where the kernel's or programs' is");
    }
    memory::map_device(start, end).map_err(|_| "its memory cannot be mapped")?;
    let mut pixels = Pixels {
        base: start,
        width: screen.width as usize,
        height: screen.height as usize,
        stride: screen.stride as usize,
    };
    let columns = pixels.width / font::WIDTH;
    let rows = pixels.height / font::HEIGHT;
    let mut text = Text::new(columns, rows).ok_or("it is too small for text")?;
    pixels.clear(0, pixels.height);
    text.start(&mut pixels);
    SCREEN.with(|s| *s = Some((text, pixels)));
    Ok((columns, rows))
}

/// Shows one byte of the console's output. Skipped if the screen is busy:
/// only a crash in the middle of drawing can find it so, and the serial
/// line still gets the report.
pub fn show(byte: u8) {
    SCREEN.try_with(|s| {
        if let Some((text, pixels)) = s {
            text.show(byte, pixels);
        }
    });
}
