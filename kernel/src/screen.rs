//! Text on the PC's screen (D112, D119): letter cells with a cursor, which
//! scroll half a screen at a time. Only the kernel draws on the screen;
//! programs reach it through the console, like the serial line.
//!
//! It keeps no copy of what it shows, only where the cursor is (D124): the
//! screen itself is the only copy, so a typed line dropped from memory is
//! not kept here either. The board does the drawing, on the pixels.
//!
//! Plain logic, so it is built and tested on the Mac too.

/// What the board can do on its screen.
pub trait Surface {
    /// Draws one letter in a cell, over whatever was there.
    fn draw(&mut self, column: usize, row: usize, byte: u8);
    /// Shows the cursor in a cell if it is not shown, or takes it away if
    /// it is: twice gives back exactly what was there.
    fn flip_cursor(&mut self, column: usize, row: usize);
    /// Moves every row up by `rows`, and clears the rows left at the
    /// bottom.
    fn scroll(&mut self, rows: usize);
}

pub struct Text {
    columns: usize,
    rows: usize,
    column: usize,
    row: usize,
    /// Whether the cursor is shown where `column` and `row` say.
    cursor: bool,
}

impl Text {
    /// Text on a screen of this many cells, which starts empty, or `None`
    /// if there is no room.
    pub fn new(columns: usize, rows: usize) -> Option<Self> {
        if columns == 0 || rows < 2 {
            return None;
        }
        Some(Self {
            columns,
            rows,
            column: 0,
            row: 0,
            cursor: false,
        })
    }

    /// Shows one byte of the console's output.
    pub fn show(&mut self, byte: u8, screen: &mut dyn Surface) {
        self.hide_cursor(screen);
        match byte {
            b'\n' => self.new_line(screen),
            b'\r' => self.column = 0,
            0x08 => self.column = self.column.saturating_sub(1),
            b' '..=b'~' => {
                if self.column == self.columns {
                    self.new_line(screen);
                }
                screen.draw(self.column, self.row, byte);
                self.column += 1;
            }
            // Anything else would mean something only to a terminal.
            _ => {}
        }
        self.show_cursor(screen);
    }

    /// Shows the cursor on a screen just cleared.
    pub fn start(&mut self, screen: &mut dyn Surface) {
        self.show_cursor(screen);
    }

    fn show_cursor(&mut self, screen: &mut dyn Surface) {
        // At the right edge it waits, unseen, until the next letter wraps.
        if !self.cursor && self.column < self.columns {
            screen.flip_cursor(self.column, self.row);
            self.cursor = true;
        }
    }

    fn hide_cursor(&mut self, screen: &mut dyn Surface) {
        if self.cursor {
            screen.flip_cursor(self.column, self.row);
            self.cursor = false;
        }
    }

    // WHY: half a screen at a time. Moving every pixel is the slow part,
    // and this does it once every half screen of lines, not on every line.
    fn new_line(&mut self, screen: &mut dyn Surface) {
        self.column = 0;
        self.row += 1;
        if self.row < self.rows {
            return;
        }
        let keep = self.rows / 2;
        screen.scroll(self.rows - keep);
        self.row = keep;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A screen that records what it shows, cell by cell, and checks that
    /// it is used as promised.
    struct Screen {
        columns: usize,
        rows: usize,
        cells: Vec<u8>,
        cursor: Option<(usize, usize)>,
        scrolls: usize,
    }

    impl Surface for Screen {
        fn draw(&mut self, column: usize, row: usize, byte: u8) {
            assert!(
                column < self.columns && row < self.rows,
                "drew off the screen"
            );
            assert_ne!(self.cursor, Some((column, row)), "drew over the cursor");
            self.cells[row * self.columns + column] = byte;
        }

        fn flip_cursor(&mut self, column: usize, row: usize) {
            assert!(column < self.columns && row < self.rows);
            self.cursor = match self.cursor {
                Some(at) => {
                    assert_eq!(at, (column, row), "two cursors at once");
                    None
                }
                None => Some((column, row)),
            };
        }

        fn scroll(&mut self, rows: usize) {
            assert_eq!(self.cursor, None, "scrolled the cursor away");
            let gone = rows * self.columns;
            self.cells.copy_within(gone.., 0);
            let cleared = self.cells.len() - gone;
            self.cells[cleared..].fill(b' ');
            self.scrolls += 1;
        }
    }

    struct Terminal {
        text: Text,
        screen: Screen,
    }

    impl Terminal {
        fn new(columns: usize, rows: usize) -> Self {
            let mut t = Self {
                text: Text::new(columns, rows).unwrap(),
                screen: Screen {
                    columns,
                    rows,
                    cells: vec![b' '; columns * rows],
                    cursor: None,
                    scrolls: 0,
                },
            };
            t.text.start(&mut t.screen);
            t
        }

        fn show(&mut self, bytes: &[u8]) {
            for &b in bytes {
                self.text.show(b, &mut self.screen);
            }
        }

        /// One row as it looks: the cursor shows as `_` on an empty cell.
        fn row(&self, row: usize) -> String {
            let s = &self.screen;
            (0..s.columns)
                .map(|c| match s.cells[row * s.columns + c] {
                    b' ' if s.cursor == Some((c, row)) => '_',
                    b => char::from(b),
                })
                .collect()
        }

        fn rows(&self) -> Vec<String> {
            (0..self.screen.rows).map(|r| self.row(r)).collect()
        }
    }

    #[test]
    fn text_goes_where_the_cursor_is() {
        let mut t = Terminal::new(8, 4);
        assert_eq!(t.row(0), "_       ");
        t.show(b"hi\nthere");
        assert_eq!(t.row(0), "hi      ");
        assert_eq!(t.row(1), "there_  ");
        // Back over a letter, then rubbed out as the shell does.
        t.show(b"\x08 \x08");
        assert_eq!(t.row(1), "ther_   ");
        // Back to the start of the line: the cursor sits on the T.
        t.show(b"\r");
        assert_eq!(t.screen.cursor, Some((0, 1)));
        t.show(b"T");
        assert_eq!(t.row(1), "Ther    ");
        assert_eq!(t.screen.cursor, Some((1, 1)));
    }

    #[test]
    fn long_lines_wrap_and_control_codes_do_nothing() {
        let mut t = Terminal::new(4, 4);
        t.show(b"abcdefg\x1b\x00\x07\xff");
        assert_eq!(t.row(0), "abcd");
        assert_eq!(t.row(1), "efg_");
        // Exactly full: the cursor waits at the edge until more comes.
        t.show(b"h");
        assert_eq!(t.row(1), "efgh");
        assert_eq!(t.screen.cursor, None);
        assert_eq!(t.row(2), "    ");
        t.show(b"i");
        assert_eq!(t.row(2), "i_  ");
    }

    #[test]
    fn a_full_screen_scrolls_by_half() {
        let mut t = Terminal::new(3, 4);
        t.show(b"1\n2\n3\n4");
        assert_eq!(t.rows(), ["1  ", "2  ", "3  ", "4_ "]);
        assert_eq!(t.screen.scrolls, 0);
        t.show(b"\n");
        // The bottom two lines move up; the cursor starts the next one.
        assert_eq!(t.rows(), ["3  ", "4  ", "_  ", "   "]);
        assert_eq!(t.screen.scrolls, 1);
        t.show(b"5\n6\n7");
        assert_eq!(t.rows(), ["5  ", "6  ", "7_ ", "   "]);
        assert_eq!(t.screen.scrolls, 2);
    }

    #[test]
    fn a_long_run_of_output_keeps_one_cursor() {
        let mut t = Terminal::new(5, 3);
        for b in 0..=255u8 {
            t.show(&[b, b'\x08', b, b'\r', b'\n']);
        }
        // The screen's own checks held all along; one cursor is left.
        assert!(t.screen.cursor.is_some());
    }

    #[test]
    fn a_screen_needs_room() {
        assert!(Text::new(0, 10).is_none());
        assert!(Text::new(10, 1).is_none());
        assert!(Text::new(1, 2).is_some());
    }
}
