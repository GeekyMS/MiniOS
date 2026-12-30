//! A strict loader for programs in ELF files (D85). Only arithmetic and
//! checks: the bytes come in, a description of the pages goes out. Anything
//! it does not expect is refused, so that a hostile file can only fail.
//!
//! Accepted: a 64-bit little-endian file for this processor (AArch64 on the
//! Pi, x86-64 on a PC) that can run at any address
//! (position-independent), made of parts that start on page boundaries and
//! follow each other with no gaps, none both writable and runnable, needing
//! no libraries, with only the simplest kind of address fix-up.
use crate::paging::{PAGE, ProgramAccess};

/// The most memory a program file may describe.
pub const MAX_SPAN: usize = 16 << 20;
const MAX_PARTS: usize = 4;
const MAX_FIXUPS: usize = 1 << 16;

const LOAD: u32 = 1;
const DYNAMIC: u32 = 2;
const NOTE: u32 = 4;
const PHDR: u32 = 6;
const GNU_EH_FRAME: u32 = 0x6474_e550;
const GNU_STACK: u32 = 0x6474_e551;
const GNU_RELRO: u32 = 0x6474_e552;
const GNU_PROPERTY: u32 = 0x6474_e553;

const RUN: u32 = 1;
const WRITE: u32 = 2;

const DT_NULL: u64 = 0;
const DT_NEEDED: u64 = 1;
const DT_PLTRELSZ: u64 = 2;
const DT_RELA: u64 = 7;
const DT_RELASZ: u64 = 8;
const DT_RELAENT: u64 = 9;
const DT_REL: u64 = 17;
const DT_TEXTREL: u64 = 22;
const DT_JMPREL: u64 = 23;
const DT_FLAGS: u64 = 30;
const DF_TEXTREL: u64 = 4;
/// The processor, and the fix-up "put the program's start address plus
/// this number here", for the machine the kernel is built for. The Mac's
/// tests use the Pi's.
#[cfg(not(target_arch = "x86_64"))]
const MACHINE: u16 = 183;
#[cfg(not(target_arch = "x86_64"))]
const RELATIVE: u64 = 1027;
#[cfg(target_arch = "x86_64")]
const MACHINE: u16 = 62;
#[cfg(target_arch = "x86_64")]
const RELATIVE: u64 = 8;
/// Where instructions may start: on the Pi every 4 bytes, on a PC
/// anywhere.
#[cfg(not(target_arch = "x86_64"))]
const INSTRUCTION: usize = 4;
#[cfg(target_arch = "x86_64")]
const INSTRUCTION: usize = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElfError {
    /// Not an ELF file for this processor, or not one that can run anywhere.
    Kind,
    /// A number points outside the file or the program.
    OutOfBounds,
    /// Parts that overlap, leave gaps, or do not start on a page.
    Shape,
    /// A part both writable and runnable.
    WritableCode,
    /// Needs something the kernel does not offer: libraries, an
    /// interpreter, thread-local storage, or a kind of fix-up.
    Unsupported,
    TooBig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Part {
    /// Where it starts, counted from the program's first byte.
    at: usize,
    /// What the file holds for it. The rest is zero.
    file: (usize, usize),
    pages: usize,
    access: ProgramAccess,
}

/// A checked program, ready to be copied into memory.
#[derive(Debug, Clone, Copy)]
pub struct Image<'a> {
    bytes: &'a [u8],
    parts: [Option<Part>; MAX_PARTS],
    /// Where to start, counted from the program's first byte.
    pub entry: usize,
    /// The fix-up table, as a place in the file.
    fixups: (usize, usize),
    pub pages: usize,
}

fn read<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N], ElfError> {
    let end = at.checked_add(N).ok_or(ElfError::OutOfBounds)?;
    let mut out = [0; N];
    out.copy_from_slice(bytes.get(at..end).ok_or(ElfError::OutOfBounds)?);
    Ok(out)
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, ElfError> {
    read(bytes, at).map(u16::from_le_bytes)
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, ElfError> {
    read(bytes, at).map(u32::from_le_bytes)
}

fn u64_at(bytes: &[u8], at: usize) -> Result<u64, ElfError> {
    read(bytes, at).map(u64::from_le_bytes)
}

fn size(n: u64) -> Result<usize, ElfError> {
    usize::try_from(n).map_err(|_| ElfError::OutOfBounds)
}

/// A place in the file, checked to be inside it.
fn in_file(bytes: &[u8], offset: u64, length: u64) -> Result<(usize, usize), ElfError> {
    let start = size(offset)?;
    let end = start
        .checked_add(size(length)?)
        .ok_or(ElfError::OutOfBounds)?;
    if end > bytes.len() {
        return Err(ElfError::OutOfBounds);
    }
    Ok((start, end))
}

impl<'a> Image<'a> {
    pub fn check(bytes: &'a [u8]) -> Result<Self, ElfError> {
        if read::<4>(bytes, 0)? != *b"\x7fELF"
            || read::<4>(bytes, 4)? != [2, 1, 1, 0]
            || u16_at(bytes, 16)? != 3
            || u16_at(bytes, 18)? != MACHINE
            || u32_at(bytes, 20)? != 1
        {
            return Err(ElfError::Kind);
        }
        let entry = size(u64_at(bytes, 24)?)?;
        let table = size(u64_at(bytes, 32)?)?;
        if u16_at(bytes, 54)? != 56 {
            return Err(ElfError::Kind);
        }
        let count = usize::from(u16_at(bytes, 56)?);
        if count > 16 {
            return Err(ElfError::Unsupported);
        }

        let mut parts = [None; MAX_PARTS];
        let mut found = 0;
        let mut next_at = 0;
        let mut dynamic = None;
        for i in 0..count {
            let h = table.checked_add(i * 56).ok_or(ElfError::OutOfBounds)?;
            let kind = u32_at(bytes, h)?;
            let flags = u32_at(bytes, h + 4)?;
            let offset = u64_at(bytes, h + 8)?;
            let address = u64_at(bytes, h + 16)?;
            let file_size = u64_at(bytes, h + 32)?;
            let memory_size = u64_at(bytes, h + 40)?;
            match kind {
                LOAD => {}
                DYNAMIC => {
                    dynamic = Some(in_file(bytes, offset, file_size)?);
                    continue;
                }
                GNU_STACK if flags & RUN != 0 => return Err(ElfError::WritableCode),
                NOTE | PHDR | GNU_EH_FRAME | GNU_STACK | GNU_RELRO | GNU_PROPERTY => continue,
                // An interpreter, thread-local storage, anything else.
                _ => return Err(ElfError::Unsupported),
            }
            let at = size(address)?;
            // Each part starts on a page, right after the one before.
            if at % PAGE != 0 || offset % PAGE as u64 != 0 || at != next_at {
                return Err(ElfError::Shape);
            }
            if file_size > memory_size || memory_size == 0 {
                return Err(ElfError::Shape);
            }
            let file = in_file(bytes, offset, file_size)?;
            if memory_size > MAX_SPAN as u64 {
                return Err(ElfError::TooBig);
            }
            let pages = size(memory_size)?.div_ceil(PAGE);
            next_at = at
                .checked_add(pages * PAGE)
                .filter(|&end| end <= MAX_SPAN)
                .ok_or(ElfError::TooBig)?;
            let access = match (flags & WRITE != 0, flags & RUN != 0) {
                (true, true) => return Err(ElfError::WritableCode),
                (false, true) => ProgramAccess::Code,
                (true, false) => ProgramAccess::Data,
                (false, false) => ProgramAccess::ReadOnly,
            };
            let slot = parts.get_mut(found).ok_or(ElfError::Unsupported)?;
            *slot = Some(Part {
                at,
                file,
                pages,
                access,
            });
            found += 1;
        }
        let mut image = Self {
            bytes,
            parts,
            entry,
            fixups: (0, 0),
            pages: next_at / PAGE,
        };
        if image.pages == 0 {
            return Err(ElfError::Shape);
        }
        if image.access_at(entry) != Some(ProgramAccess::Code) || !entry.is_multiple_of(INSTRUCTION)
        {
            return Err(ElfError::OutOfBounds);
        }
        if let Some(dynamic) = dynamic {
            image.fixups = image.read_dynamic(dynamic)?;
        }
        image.check_fixups()?;
        Ok(image)
    }

    fn part_at(&self, at: usize) -> Option<&Part> {
        self.parts
            .iter()
            .flatten()
            .find(|p| (p.at..p.at + p.pages * PAGE).contains(&at))
    }

    fn access_at(&self, at: usize) -> Option<ProgramAccess> {
        self.part_at(at).map(|p| p.access)
    }

    /// Where in the file the program's byte `at` comes from, if the file
    /// holds `length` bytes there.
    fn file_place(&self, at: usize, length: usize) -> Result<(usize, usize), ElfError> {
        let part = self.part_at(at).ok_or(ElfError::OutOfBounds)?;
        let start = part.file.0 + (at - part.at);
        let end = start.checked_add(length).ok_or(ElfError::OutOfBounds)?;
        if end > part.file.1 {
            return Err(ElfError::OutOfBounds);
        }
        Ok((start, end))
    }

    fn read_dynamic(&self, (start, end): (usize, usize)) -> Result<(usize, usize), ElfError> {
        let (mut table, mut length, mut entry_size) = (None, 0, 24);
        let mut at = start;
        while at + 16 <= end {
            let tag = u64_at(self.bytes, at)?;
            let value = u64_at(self.bytes, at + 8)?;
            match tag {
                DT_NULL => break,
                DT_RELA => table = Some(size(value)?),
                DT_RELASZ => length = size(value)?,
                DT_RELAENT => entry_size = value,
                DT_FLAGS if value & DF_TEXTREL != 0 => return Err(ElfError::Unsupported),
                DT_NEEDED | DT_PLTRELSZ | DT_REL | DT_TEXTREL | DT_JMPREL => {
                    return Err(ElfError::Unsupported);
                }
                _ => {}
            }
            at += 16;
        }
        if entry_size != 24 || length % 24 != 0 || length / 24 > MAX_FIXUPS {
            return Err(ElfError::Unsupported);
        }
        match table {
            Some(table) => self.file_place(table, length),
            None if length == 0 => Ok((0, 0)),
            None => Err(ElfError::OutOfBounds),
        }
    }

    fn fixups(&self) -> impl Iterator<Item = (usize, u64, u64)> + '_ {
        let (start, end) = self.fixups;
        (start..end).step_by(24).map(|at| {
            let get = |o| u64_at(self.bytes, at + o).unwrap_or(u64::MAX);
            (at, get(0), get(8))
        })
    }

    /// Every fix-up writes a place inside the program into writable memory
    /// of the program, never into code or constants.
    fn check_fixups(&self) -> Result<(), ElfError> {
        for (_, place, kind) in self.fixups() {
            if kind != RELATIVE {
                return Err(ElfError::Unsupported);
            }
            let place = size(place)?;
            if place % 8 != 0 || self.access_at(place) != Some(ProgramAccess::Data) {
                return Err(ElfError::OutOfBounds);
            }
        }
        for (at, _, _) in self.fixups() {
            let addend = u64_at(self.bytes, at + 16)?;
            if addend > (self.pages * PAGE) as u64 {
                return Err(ElfError::OutOfBounds);
            }
        }
        Ok(())
    }

    /// Who may do what with page `page` of the program.
    pub fn access(&self, page: usize) -> ProgramAccess {
        self.access_at(page * PAGE)
            .unwrap_or(ProgramAccess::ReadOnly)
    }

    /// Fills page `page` for a program placed at `base`, fix-ups applied.
    pub fn fill(&self, page: usize, base: usize, out: &mut [u8]) {
        let Some(part) = self.part_at(page * PAGE) else {
            return;
        };
        let range = page * PAGE..(page + 1) * PAGE;
        let from = part.file.0 + (range.start - part.at);
        let to = (from + PAGE).min(part.file.1);
        if let Some(src) = self.bytes.get(from..to.max(from))
            && let Some(dst) = out.get_mut(..src.len())
        {
            dst.copy_from_slice(src);
        }
        for (at, place, _) in self.fixups() {
            let place = place as usize;
            if !range.contains(&place) {
                continue;
            }
            let addend = u64_at(self.bytes, at + 16).unwrap_or(0);
            let value = (base as u64).wrapping_add(addend);
            let o = place - range.start;
            if let Some(dst) = out.get_mut(o..o + 8) {
                dst.copy_from_slice(&value.to_le_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests;
