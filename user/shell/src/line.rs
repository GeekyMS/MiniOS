//! The shell's line editing and command parsing (D95, D100). Plain code
//! that makes no requests, so the tests on the Mac run it as it is.

/// The longest line that can be typed (D100). Keys past it are ignored.
pub const MAX_LINE: usize = 128;
/// The most commands the shell can be given.
pub const MAX_COMMANDS: usize = 8;

/// What a key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Nothing,
    /// Added to the line: show it.
    Show(u8),
    /// The last character was removed: rub it out.
    Erase,
    /// The line is done.
    Enter,
    /// Ctrl-C: the line is dropped.
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Escape {
    No,
    /// After ESC.
    Started,
    /// After ESC [ or ESC O, until the sequence's last byte.
    Sequence,
}

pub struct Editor {
    line: [u8; MAX_LINE],
    length: usize,
    escape: Escape,
    after_return: bool,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new()
    }
}

impl Editor {
    pub const fn new() -> Self {
        Self {
            line: [0; MAX_LINE],
            length: 0,
            escape: Escape::No,
            after_return: false,
        }
    }

    pub fn key(&mut self, byte: u8) -> Key {
        // WHY: keys like the arrows send ESC and more. Their bytes must not
        // land in the line, and nothing typed goes back out as a control
        // sequence.
        match self.escape {
            Escape::Started => {
                self.escape = if byte == b'[' || byte == b'O' {
                    Escape::Sequence
                } else {
                    Escape::No
                };
                return Key::Nothing;
            }
            Escape::Sequence => {
                if (0x40..=0x7e).contains(&byte) {
                    self.escape = Escape::No;
                }
                return Key::Nothing;
            }
            Escape::No => {}
        }
        let after_return = core::mem::take(&mut self.after_return);
        match byte {
            0x1b => {
                self.escape = Escape::Started;
                Key::Nothing
            }
            b'\r' => {
                self.after_return = true;
                Key::Enter
            }
            // Some terminals send both for Enter.
            b'\n' if after_return => Key::Nothing,
            b'\n' => Key::Enter,
            0x03 => {
                self.clear();
                Key::Cancel
            }
            0x08 | 0x7f if self.length > 0 => {
                self.length -= 1;
                self.line[self.length] = 0;
                Key::Erase
            }
            b' '..=b'~' if self.length < MAX_LINE => {
                self.line[self.length] = byte;
                self.length += 1;
                Key::Show(byte)
            }
            _ => Key::Nothing,
        }
    }

    pub fn line(&self) -> &[u8] {
        &self.line[..self.length]
    }

    /// Empties the line, wiping it: it may have held a password.
    pub fn clear(&mut self) {
        self.line = [0; MAX_LINE];
        self.length = 0;
    }
}

/// What a command is given besides its print ticket and its text (D95).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The one folder named on the line.
    Folder,
    /// The one file named on the line.
    File,
    /// The program list (D97).
    Programs,
    /// Nothing else.
    Text,
}

/// The commands the kernel gave the shell, in the order of its start
/// tickets: `name:kind` words, such as `ls:folder cat:file`.
pub struct Commands<'a> {
    list: [(&'a [u8], Kind); MAX_COMMANDS],
    count: usize,
}

impl<'a> Commands<'a> {
    pub fn parse(text: &'a [u8]) -> Self {
        let mut c = Self {
            list: [(&[], Kind::Text); MAX_COMMANDS],
            count: 0,
        };
        for word in words(text).take(MAX_COMMANDS) {
            let (name, kind) = split_at(word, b':').unwrap_or((word, &[]));
            let kind = match kind {
                b"folder" => Kind::Folder,
                b"file" => Kind::File,
                b"programs" => Kind::Programs,
                // Anything unknown gets the least.
                _ => Kind::Text,
            };
            c.list[c.count] = (name, kind);
            c.count += 1;
        }
        c
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn iter(&self) -> impl Iterator<Item = (&'a [u8], Kind)> + '_ {
        self.list[..self.count].iter().copied()
    }

    fn find(&self, name: &[u8]) -> Option<(usize, Kind)> {
        self.iter()
            .enumerate()
            .find(|(_, (n, _))| *n == name)
            .map(|(i, (_, kind))| (i, kind))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disk {
    Memory,
    Card,
}

/// A command to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan<'a> {
    /// Its place in the command list.
    pub command: usize,
    pub name: &'a [u8],
    pub kind: Kind,
    /// The folder or file named, for `Folder` and `File`. An empty path is
    /// the whole disk.
    pub target: Option<(Disk, &'a [u8])>,
    /// Everything after the command's name (D100).
    pub text: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line<'a> {
    Empty,
    Help,
    Run(Plan<'a>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem<'a> {
    Unknown(&'a [u8]),
    /// The command needs a folder or file, and none was named.
    NeedsPath,
    /// More than one was named: a command gets one (D95).
    TooMany,
    /// No `mem:` or `card:` in front.
    NoDisk,
    BadDisk(&'a [u8]),
}

pub fn plan<'a>(commands: &Commands, line: &'a [u8]) -> Result<Line<'a>, Problem<'a>> {
    let line = trim(line);
    let mut parts = words(line);
    let Some(name) = parts.next() else {
        return Ok(Line::Empty);
    };
    if name == b"help" {
        return Ok(Line::Help);
    }
    let (command, kind) = commands.find(name).ok_or(Problem::Unknown(name))?;
    let text = trim(&line[name.len()..]);
    let target = match kind {
        Kind::Folder | Kind::File => {
            let path = parts.next().ok_or(Problem::NeedsPath)?;
            if parts.next().is_some() {
                return Err(Problem::TooMany);
            }
            let (disk, path) = split_at(path, b':').ok_or(Problem::NoDisk)?;
            let disk = match disk {
                b"mem" => Disk::Memory,
                b"card" => Disk::Card,
                _ => return Err(Problem::BadDisk(disk)),
            };
            Some((disk, path))
        }
        Kind::Programs | Kind::Text => None,
    };
    Ok(Line::Run(Plan {
        command,
        name,
        kind,
        target,
        text,
    }))
}

/// The tickets a command gets, as a mask of the shell's ticket numbers
/// (D95): its print ticket, and only the one thing its kind allows.
pub fn chosen(kind: Kind, print: u64, opened: Option<u64>, programs: u64) -> Option<u64> {
    let one = |t: u64| (t < 64).then(|| 1 << t);
    let print = one(print)?;
    match kind {
        Kind::Folder | Kind::File => Some(print | one(opened?)?),
        Kind::Programs => Some(print | one(programs)?),
        Kind::Text => Some(print),
    }
}

fn words(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split(|&b| b == b' ').filter(|w| !w.is_empty())
}

fn trim(text: &[u8]) -> &[u8] {
    let start = text.iter().position(|&b| b != b' ').unwrap_or(text.len());
    let end = text
        .iter()
        .rposition(|&b| b != b' ')
        .map_or(start, |e| e + 1);
    &text[start..end.max(start)]
}

fn split_at(text: &[u8], at: u8) -> Option<(&[u8], &[u8])> {
    let i = text.iter().position(|&b| b == at)?;
    Some((&text[..i], &text[i + 1..]))
}
