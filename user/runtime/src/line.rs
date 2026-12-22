//! A line of text built up in place, for programs without a heap.

/// The longest line it holds. More is dropped.
pub const MAX: usize = 256;

pub struct Line {
    bytes: [u8; MAX],
    length: usize,
}

impl Default for Line {
    fn default() -> Self {
        Self::new()
    }
}

impl Line {
    pub const fn new() -> Self {
        Self {
            bytes: [0; MAX],
            length: 0,
        }
    }

    /// Adds what fits.
    pub fn add(&mut self, text: &[u8]) -> &mut Self {
        for &b in text {
            if let Some(slot) = self.bytes.get_mut(self.length) {
                *slot = b;
                self.length += 1;
            }
        }
        self
    }

    /// Adds a number in decimal, right-aligned in `width` places.
    pub fn number(&mut self, n: u64, width: usize) -> &mut Self {
        let mut digits = [0; 20];
        let mut at = digits.len();
        let mut n = n;
        loop {
            at -= 1;
            digits[at] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        let digits = &digits[at..];
        for _ in digits.len()..width {
            self.add(b" ");
        }
        self.add(digits)
    }

    /// Adds spaces up to column `column`.
    pub fn pad(&mut self, column: usize) -> &mut Self {
        while self.length < column.min(MAX) {
            self.add(b" ");
        }
        self
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.bytes.get(..self.length).unwrap_or(&[])
    }

    pub fn clear(&mut self) {
        self.length = 0;
    }
}
