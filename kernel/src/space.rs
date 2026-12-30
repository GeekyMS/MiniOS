//! A program's memory: its page tables, its pages and its limit (D68 to
//! D70). The program sees it through its own page tables; the kernel only
//! through the window, one page at a time.
use alloc::vec::Vec;
use core::ops::Range;

use crate::arch;
use crate::arch::lock::Lock;
use crate::arch::memory::{
    self, ProgramFrame, allocate_frame, allocate_program_frame, contents, free_frame,
    free_program_frame, is_program_memory, with_program_frame,
};
use crate::board::rng;
use crate::elf::Image;
use crate::frames::{FRAME_SIZE, Frame};
use crate::layout::{Layout, MAX_EXTRA, program_range};
use crate::paging::{
    PAGE, ProgramAccess, ProgramTables, audit_program_tables, index, link_target, program_link,
    program_page,
};

/// Each program's stack.
const STACK_PAGES: usize = 4;

/// Which of a program's tables has an entry per 1 GB (`index(_, 1)`). On
/// the Pi that is the top one. A PC has one level more: the top table's
/// first entry links to that table, and its last is the door into the
/// kernel (D121), the same for every program.
#[cfg(target_arch = "x86_64")]
const FIRST: usize = 1;
#[cfg(not(target_arch = "x86_64"))]
const FIRST: usize = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceError {
    /// It would go over its memory limit (D69).
    OverLimit,
    /// The machine is out of memory.
    NoMemory,
    /// Every address-space number is in use.
    TooManyPrograms,
    /// No random numbers for its addresses (D70). Refused rather than
    /// loaded somewhere predictable.
    NoRandomness,
    /// The program does not fit in the room it would have.
    TooBig,
}

/// Address-space numbers in use. 0 is the kernel's, which maps nothing.
static NUMBERS: Lock<[bool; 256]> = Lock::new([false; 256]);

/// What a program is made of: plain code (the built-in assembly programs),
/// or a checked program file (D85).
#[derive(Clone, Copy)]
pub enum Code<'a> {
    Flat(&'a [u8]),
    Elf(Image<'a>),
}

impl Code<'_> {
    fn pages(&self) -> usize {
        match self {
            Code::Flat(bytes) => bytes.len().div_ceil(PAGE).max(1),
            Code::Elf(image) => image.pages,
        }
    }

    fn access(&self, page: usize) -> ProgramAccess {
        match self {
            Code::Flat(_) => ProgramAccess::Code,
            Code::Elf(image) => image.access(page),
        }
    }

    fn fill(&self, page: usize, base: usize, out: &mut [u8]) {
        match self {
            Code::Flat(bytes) => {
                let chunk = bytes.chunks(PAGE).nth(page).unwrap_or_default();
                if let Some(to) = out.get_mut(..chunk.len()) {
                    to.copy_from_slice(chunk);
                }
            }
            Code::Elf(image) => image.fill(page, base, out),
        }
    }

    /// Where it starts running, from its first byte.
    pub fn entry(&self) -> usize {
        match self {
            Code::Flat(_) => 0,
            Code::Elf(image) => image.entry,
        }
    }
}

/// One part of a program's memory: pages one after the other, each with
/// its own rules.
struct Region {
    start: usize,
    access: ProgramAccess,
    frames: Vec<(ProgramFrame, ProgramAccess)>,
}

impl Region {
    fn new(start: usize, access: ProgramAccess) -> Self {
        Self {
            start,
            access,
            frames: Vec::new(),
        }
    }

    fn end(&self) -> usize {
        self.start + self.frames.len() * PAGE
    }

    fn page(&mut self, address: usize) -> Option<(&mut ProgramFrame, ProgramAccess)> {
        let offset = address.checked_sub(self.start)?;
        let (frame, access) = self.frames.get_mut(offset / PAGE)?;
        Some((frame, *access))
    }

    /// Where the page at `address` is, and its rules, if this part has it.
    fn look_up(&self, address: usize) -> Option<(usize, ProgramAccess)> {
        let offset = address.checked_sub(self.start)?;
        let (frame, access) = self.frames.get(offset / PAGE)?;
        Some((frame.address(), *access))
    }
}

pub struct Space {
    number: u8,
    /// Table 0 is the top one.
    tables: Vec<Frame>,
    code: Region,
    stack: Region,
    extra: Region,
    layout: Layout,
    limit_pages: usize,
    used_pages: usize,
    /// Lent to programs it started (D69).
    lent_pages: usize,
}

impl Space {
    /// Memory for a program with this code, at random places, using at most
    /// `limit` bytes including its page tables.
    pub fn new(code: &Code, limit: usize) -> Result<Self, SpaceError> {
        let mut random = [0; 6];
        for r in &mut random {
            *r = rng::random().ok_or(SpaceError::NoRandomness)?;
        }
        let code_pages = code.pages();
        let layout = Layout::choose(random, code_pages, STACK_PAGES).ok_or(SpaceError::TooBig)?;
        let number = NUMBERS.with(|used| {
            let free = (1..used.len()).find(|&n| !used[n])?;
            used[free] = true;
            u8::try_from(free).ok()
        });
        let mut space = Self {
            number: number.ok_or(SpaceError::TooManyPrograms)?,
            tables: Vec::new(),
            code: Region::new(layout.code, ProgramAccess::Code),
            stack: Region::new(layout.stack_guard + PAGE, ProgramAccess::Data),
            extra: Region::new(layout.extra, ProgramAccess::Data),
            layout,
            limit_pages: limit / PAGE,
            used_pages: 0,
            lent_pages: 0,
        };
        // From here on, dropping `space` gives back everything taken so far.
        space.charge(1)?;
        let top = allocate_frame().ok_or(SpaceError::NoMemory)?;
        push(&mut space.tables, top)?;
        #[cfg(target_arch = "x86_64")]
        {
            space.charge(1)?;
            let first = allocate_frame().ok_or(SpaceError::NoMemory)?;
            let link = program_link(first.address());
            push(&mut space.tables, first)?;
            let top = space.table(0).ok_or(SpaceError::NoMemory)?;
            set(top, 0, link);
            set(top, 511, arch::door_entry());
        }
        let base = layout.code;
        for page in 0..code_pages {
            let fill = |bytes: &mut [u8; FRAME_SIZE]| code.fill(page, base, bytes);
            space.add_page(Part::Code, Some(code.access(page)), fill)?;
        }
        for _ in 0..STACK_PAGES {
            space.add_page(Part::Stack, None, |_| ())?;
        }
        if let Err(why) = space.audit() {
            panic!("bad program page tables: {why}");
        }
        Ok(space)
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// What the processor needs to switch to this memory.
    pub fn register(&self) -> u64 {
        let top = self.tables.first().map_or(0, Frame::address);
        arch::program_tables(self.number, top)
    }

    pub fn is_stack_guard(&self, address: u64) -> bool {
        (self.layout.stack_guard..self.layout.stack_guard + PAGE).contains(&(address as usize))
    }

    fn charge(&mut self, pages: usize) -> Result<(), SpaceError> {
        let used = self.used_pages.saturating_add(pages);
        if used.saturating_add(self.lent_pages) > self.limit_pages {
            return Err(SpaceError::OverLimit);
        }
        self.used_pages = used;
        Ok(())
    }

    /// Sets aside part of its limit for a program it starts.
    pub fn lend(&mut self, pages: usize) -> Result<(), SpaceError> {
        let lent = self.lent_pages.saturating_add(pages);
        if lent.saturating_add(self.used_pages) > self.limit_pages {
            return Err(SpaceError::OverLimit);
        }
        self.lent_pages = lent;
        Ok(())
    }

    /// Takes back what it lent, once that program has ended.
    pub fn take_back(&mut self, pages: usize) {
        self.lent_pages = self.lent_pages.saturating_sub(pages);
    }

    /// Adds `pages` pages of extra memory and returns where they start. If
    /// it fails halfway, what was added stays and counts.
    pub fn grow(&mut self, pages: usize) -> Result<usize, SpaceError> {
        let start = self.extra.end();
        let room = (self.layout.extra + MAX_EXTRA - start) / PAGE;
        if pages > room {
            return Err(SpaceError::TooBig);
        }
        let added = (0..pages).try_for_each(|_| self.add_page(Part::Extra, None, |_| ()));
        // Checked whether or not it got all it asked for (D125).
        if let Err(why) = self.audit() {
            panic!("bad program page tables: {why}");
        }
        added.map(|()| start)
    }

    /// Adds one page at the end of a part, filled in by `fill`, with the
    /// part's rules unless `access` says otherwise. On failure nothing
    /// changes, except that new tables may stay.
    fn add_page(
        &mut self,
        part: Part,
        access: Option<ProgramAccess>,
        fill: impl FnOnce(&mut [u8; FRAME_SIZE]),
    ) -> Result<(), SpaceError> {
        let address = self.region(part).end();
        // The program never runs while the kernel changes its tables, so
        // the order of these writes does not matter to the processor.
        let level_2 = self.link(FIRST, index(address, 1))?;
        let level_3 = self.link(level_2, index(address, 2))?;
        self.charge(1)?;
        let Some(mut frame) = allocate_program_frame() else {
            self.refund();
            return Err(SpaceError::NoMemory);
        };
        let region = self.region(part);
        if region.frames.try_reserve(1).is_err() {
            free_program_frame(frame);
            self.refund();
            return Err(SpaceError::NoMemory);
        }
        with_program_frame(&mut frame, fill);
        let access = access.unwrap_or(region.access);
        let entry = program_page(frame.address(), access);
        region.frames.push((frame, access));
        let table = self.table(level_3).ok_or(SpaceError::NoMemory)?;
        if get(table, index(address, 3)) != 0 {
            panic!("program page mapped twice");
        }
        set(table, index(address, 3), entry);
        Ok(())
    }

    fn region(&mut self, part: Part) -> &mut Region {
        match part {
            Part::Code => &mut self.code,
            Part::Stack => &mut self.stack,
            Part::Extra => &mut self.extra,
        }
    }

    fn refund(&mut self) {
        self.used_pages = self.used_pages.saturating_sub(1);
    }

    fn table(&mut self, which: usize) -> Option<&mut [u8; FRAME_SIZE]> {
        self.tables.get_mut(which).map(contents)
    }

    /// The table that entry `at` of table `which` links to, made if needed.
    fn link(&mut self, which: usize, at: usize) -> Result<usize, SpaceError> {
        let entry = get(self.table(which).ok_or(SpaceError::NoMemory)?, at);
        if entry != 0 {
            let target = link_target(entry);
            return self
                .tables
                .iter()
                .position(|t| Some(t.address()) == target)
                .ok_or(SpaceError::NoMemory);
        }
        self.charge(1)?;
        let Some(frame) = allocate_frame() else {
            self.refund();
            return Err(SpaceError::NoMemory);
        };
        let link = program_link(frame.address());
        if let Err(e) = push(&mut self.tables, frame) {
            self.refund();
            return Err(e);
        }
        let table = self.table(which).ok_or(SpaceError::NoMemory)?;
        set(table, at, link);
        Ok(self.tables.len() - 1)
    }

    /// Copies `out.len()` bytes of the program's memory at `address`, or
    /// says that they are not all its memory.
    pub fn read(&mut self, address: u64, out: &mut [u8]) -> Result<(), BadAddress> {
        self.each_page(address, out.len(), false, |frame, page, done| {
            let to = out.get_mut(done..done + page.len()).ok_or(BadAddress)?;
            with_program_frame(frame, |bytes| to.copy_from_slice(&bytes[page]));
            Ok(())
        })
    }

    /// Copies `bytes` into the program's memory at `address`, only where the
    /// program could write itself: never into its code or constants, so the
    /// kernel cannot be used to get round those rules.
    pub fn write(&mut self, address: u64, bytes: &[u8]) -> Result<(), BadAddress> {
        // Checked in full first, so a refused write changes nothing.
        self.check_write(address, bytes.len())?;
        self.each_page(address, bytes.len(), true, |frame, page, done| {
            let from = bytes.get(done..done + page.len()).ok_or(BadAddress)?;
            with_program_frame(frame, |to| to[page].copy_from_slice(from));
            Ok(())
        })
    }

    /// Whether the program could write `length` bytes at `address` itself.
    pub fn check_write(&mut self, address: u64, length: usize) -> Result<(), BadAddress> {
        self.each_page(address, length, true, |_, _, _| Ok(()))
    }

    /// Calls `each` with the frame, the bytes within it, and how far along
    /// it is, for every page `length` bytes at `address` touch.
    fn each_page(
        &mut self,
        address: u64,
        length: usize,
        writing: bool,
        mut each: impl FnMut(&mut ProgramFrame, Range<usize>, usize) -> Result<(), BadAddress>,
    ) -> Result<(), BadAddress> {
        let range = program_range(address, length as u64).ok_or(BadAddress)?;
        let mut done = 0;
        while done < length {
            let at = range.start + done;
            let offset = at % PAGE;
            let part = (PAGE - offset).min(length - done);
            let (frame, access) = [&mut self.code, &mut self.stack, &mut self.extra]
                .into_iter()
                .find_map(|r| r.page(at))
                .ok_or(BadAddress)?;
            if writing && access != ProgramAccess::Data {
                return Err(BadAddress);
            }
            each(frame, offset..offset + part, done)?;
            done += part;
        }
        Ok(())
    }

    /// Checks every entry of its tables against the pages it holds (D125):
    /// each page is exactly its own frame, at its own address, with its
    /// part's rules, and nothing else is there but the PC's door.
    pub fn audit(&mut self) -> Result<(), &'static str> {
        let held = self.code.frames.len() + self.stack.frames.len() + self.extra.frames.len();
        if held + self.tables.len() != self.used_pages {
            return Err("the tables do not match the program's pages");
        }
        let regions = [&self.code, &self.stack, &self.extra];
        if regions
            .iter()
            .flat_map(|r| &r.frames)
            .any(|(frame, _)| !is_program_memory(frame.address()))
        {
            return Err("kernel memory in a program's tables");
        }
        let mut view = View {
            tables: &mut self.tables,
            regions,
            held,
        };
        audit_program_tables(&mut view, door())
    }
}

/// What `audit_program_tables` sees of a program's memory.
struct View<'a> {
    tables: &'a mut Vec<Frame>,
    regions: [&'a Region; 3],
    held: usize,
}

impl ProgramTables for View<'_> {
    fn count(&self) -> usize {
        self.tables.len()
    }

    fn address(&self, table: usize) -> usize {
        self.tables.get(table).map_or(0, Frame::address)
    }

    fn entry(&mut self, table: usize, at: usize) -> u64 {
        self.tables
            .get_mut(table)
            .map_or(0, |t| get(contents(t), at))
    }

    fn expected(&self, address: usize) -> Option<(usize, ProgramAccess)> {
        self.regions.iter().find_map(|r| r.look_up(address))
    }

    fn pages(&self) -> usize {
        self.held
    }
}

impl Drop for Space {
    fn drop(&mut self) {
        // The processor may still remember translations for this number.
        memory::forget_address_space(self.number);
        for region in [&mut self.code, &mut self.stack, &mut self.extra] {
            for (frame, _) in core::mem::take(&mut region.frames) {
                free_program_frame(frame);
            }
        }
        for frame in core::mem::take(&mut self.tables) {
            free_frame(frame);
        }
        NUMBERS.with(|used| used[usize::from(self.number)] = false);
    }
}

#[derive(Clone, Copy)]
enum Part {
    Code,
    Stack,
    Extra,
}

/// The program's memory does not cover the addresses in a request.
#[derive(Debug)]
pub struct BadAddress;

/// The PC's door into the kernel, which every program's top table holds
/// (D121). The Pi has none.
#[cfg(target_arch = "x86_64")]
fn door() -> Option<u64> {
    Some(arch::door_entry())
}

#[cfg(not(target_arch = "x86_64"))]
fn door() -> Option<u64> {
    None
}

fn push(tables: &mut Vec<Frame>, frame: Frame) -> Result<(), SpaceError> {
    if tables.try_reserve(1).is_err() {
        free_frame(frame);
        return Err(SpaceError::NoMemory);
    }
    tables.push(frame);
    Ok(())
}

fn get(table: &[u8; FRAME_SIZE], at: usize) -> u64 {
    let mut bytes = [0; 8];
    if let Some(entry) = table.get(at * 8..at * 8 + 8) {
        bytes.copy_from_slice(entry);
    }
    u64::from_le_bytes(bytes)
}

fn set(table: &mut [u8; FRAME_SIZE], at: usize, value: u64) {
    if let Some(entry) = table.get_mut(at * 8..at * 8 + 8) {
        entry.copy_from_slice(&value.to_le_bytes());
    }
}
