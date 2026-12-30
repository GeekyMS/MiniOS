//! What a PC keyboard's key codes mean, on a US layout (D123): the codes
//! the PS/2 controller hands over (the classic "set 1"), turned into the
//! bytes a terminal would send. Enter is `\r`, Backspace 8, Ctrl-C 3.
//!
//! Plain logic, so it is built and tested on the Mac too.

/// The letters on keys 0x02 to 0x39, without and with Shift. 0: a key that
/// types nothing.
const PLAIN: &[u8; 0x3a] =
    b"\0\x1b1234567890-=\x08\0qwertyuiop[]\r\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
const SHIFTED: &[u8; 0x3a] =
    b"\0\x1b!@#$%^&*()_+\x08\0QWERTYUIOP{}\r\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";

const LEFT_SHIFT: u8 = 0x2a;
const RIGHT_SHIFT: u8 = 0x36;
const CTRL: u8 = 0x1d;
const CAPS_LOCK: u8 = 0x3a;
const RELEASED: u8 = 0x80;
/// The next code is one of the newer keys.
const NEWER: u8 = 0xe0;
/// Pause, which sends five more codes that mean nothing else.
const PAUSE: u8 = 0xe1;

#[derive(Default)]
pub struct Keys {
    left_shift: bool,
    right_shift: bool,
    ctrl: bool,
    caps_lock: bool,
    newer: bool,
    skip: u8,
}

impl Keys {
    pub const fn new() -> Self {
        Self {
            left_shift: false,
            right_shift: false,
            ctrl: false,
            caps_lock: false,
            newer: false,
            skip: 0,
        }
    }

    /// Takes one code from the keyboard. Returns the byte it types, if
    /// any.
    pub fn take(&mut self, code: u8) -> Option<u8> {
        if self.skip > 0 {
            self.skip -= 1;
            return None;
        }
        match code {
            NEWER => {
                self.newer = true;
                return None;
            }
            PAUSE => {
                self.skip = 5;
                return None;
            }
            _ => {}
        }
        let newer = core::mem::take(&mut self.newer);
        let pressed = code & RELEASED == 0;
        let key = code & !RELEASED;
        match (newer, key) {
            (false, LEFT_SHIFT) => self.left_shift = pressed,
            (false, RIGHT_SHIFT) => self.right_shift = pressed,
            // Both Ctrl keys: the right one is a newer key.
            (_, CTRL) => self.ctrl = pressed,
            (false, CAPS_LOCK) if pressed => self.caps_lock = !self.caps_lock,
            _ => {}
        }
        if !pressed {
            return None;
        }
        let byte = match (newer, key) {
            // The keypad's Enter and slash; every other newer key (arrows,
            // Home, Delete and so on) types nothing yet.
            (true, 0x1c) => b'\r',
            (true, 0x35) => b'/',
            (true, _) => return None,
            (false, _) => {
                let shift = self.left_shift || self.right_shift;
                let table = if shift { SHIFTED } else { PLAIN };
                let byte = *table.get(usize::from(key))?;
                // Caps Lock changes letters only, as on any keyboard.
                if self.caps_lock && byte.is_ascii_alphabetic() {
                    byte ^ 0x20
                } else {
                    byte
                }
            }
        };
        match byte {
            0 | 0x1b => None,
            b if self.ctrl && b.is_ascii_alphabetic() => Some(b & 0x1f),
            b => Some(b),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(codes: &[u8]) -> Vec<u8> {
        let mut keys = Keys::new();
        codes.iter().filter_map(|&c| keys.take(c)).collect()
    }

    /// Press and release.
    fn tap(code: u8) -> [u8; 2] {
        [code, code | RELEASED]
    }

    #[test]
    fn letters_digits_and_signs() {
        let mut codes = Vec::new();
        // "ls mem:" then Enter.
        for code in [0x26, 0x1f, 0x39, 0x32, 0x12, 0x32] {
            codes.extend(tap(code));
        }
        codes.extend([LEFT_SHIFT, 0x27, 0x27 | RELEASED, LEFT_SHIFT | RELEASED]);
        codes.extend(tap(0x1c));
        assert_eq!(typed(&codes), b"ls mem:\r");
        assert_eq!(typed(&[0x02, 0x0b, 0x0c, 0x35, 0x2b]), b"10-/\\");
        assert_eq!(
            typed(&[RIGHT_SHIFT, 0x02, 0x0b, 0x0c, 0x35, 0x2b]),
            b"!)_?|"
        );
    }

    #[test]
    fn shift_ctrl_and_caps_lock() {
        // Ctrl-C, from either Ctrl key.
        assert_eq!(typed(&[CTRL, 0x2e]), [3]);
        assert_eq!(typed(&[NEWER, CTRL, 0x2e]), [3]);
        // Released: back to plain letters.
        assert_eq!(typed(&[CTRL, CTRL | RELEASED, 0x2e]), b"c");
        // Caps Lock changes letters, not digits; Shift turns it back.
        let caps = tap(CAPS_LOCK);
        assert_eq!(typed(&[caps[0], caps[1], 0x1e, 0x02]), b"A1");
        assert_eq!(typed(&[caps[0], caps[1], LEFT_SHIFT, 0x1e, 0x02]), b"a!");
        // Twice: off again.
        assert_eq!(typed(&[caps[0], caps[1], caps[0], caps[1], 0x1e]), b"a");
    }

    #[test]
    fn keys_that_type_nothing() {
        // Escape, Tab, Alt, F1, an arrow (newer), and releases alone.
        assert_eq!(typed(&[0x01, 0x0f, 0x38, 0x3b, NEWER, 0x48]), b"");
        assert_eq!(typed(&[0x9e, 0xaa, 0xb6]), b"");
        // A newer key does not leak into the next one.
        assert_eq!(typed(&[NEWER, 0x48, 0x1e]), b"a");
        // Pause sends five more codes; they are skipped.
        assert_eq!(typed(&[PAUSE, 0x1d, 0x45, PAUSE, 0x9d, 0xc5, 0x1e]), b"a");
        // The keypad's Enter and slash.
        assert_eq!(typed(&[NEWER, 0x1c, NEWER, 0x35]), b"\r/");
        // Backspace.
        assert_eq!(typed(&[0x0e]), [8]);
        // Every code, in any order, gives only bytes the shell knows.
        let all: Vec<u8> = (0..=255).collect();
        assert!(
            typed(&all)
                .iter()
                .all(|&b| matches!(b, 3 | 8 | b'\r' | b' '..=b'~') || b < 0x20)
        );
    }
}
