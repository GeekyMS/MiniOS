//! Talking to the UEFI firmware, writing to physical memory and jumping
//! into the kernel. The only part of the loader that needs `unsafe`: the
//! firmware is reached through addresses it hands us.
use core::arch::asm;
use core::ffi::c_void;

use crate::handover::{Handover, Screen};
use crate::plan::{PAGE, Plan};

type Status = usize;
type Handle = *mut c_void;
const SUCCESS: Status = 0;

#[repr(C)]
struct Header {
    signature: u64,
    revision: u32,
    size: u32,
    crc: u32,
    reserved: u32,
}

#[repr(C)]
pub struct SystemTable {
    header: Header,
    vendor: *const u16,
    vendor_revision: u32,
    console_in_handle: Handle,
    console_in: *mut c_void,
    console_out_handle: Handle,
    console_out: *mut TextOutput,
    error_handle: Handle,
    error_out: *mut c_void,
    runtime: *mut c_void,
    boot: *mut BootServices,
    table_entries: usize,
    config: *const ConfigEntry,
}

/// One of the firmware's tables, by kind.
#[repr(C)]
struct ConfigEntry {
    guid: Guid,
    table: *const c_void,
}

#[repr(C)]
struct TextOutput {
    reset: usize,
    output_string: extern "efiapi" fn(*mut TextOutput, *const u16) -> Status,
}

#[repr(C)]
struct BootServices {
    header: Header,
    raise_priority: usize,
    restore_priority: usize,
    allocate_pages: extern "efiapi" fn(u32, u32, usize, *mut u64) -> Status,
    free_pages: usize,
    get_memory_map:
        extern "efiapi" fn(*mut usize, *mut u8, *mut usize, *mut usize, *mut u32) -> Status,
    allocate_pool: usize,
    free_pool: usize,
    /// From creating events to unloading images, none used here.
    unused: [usize; 19],
    exit_boot_services: extern "efiapi" fn(Handle, usize) -> Status,
    /// From counters to finding handles, none used here.
    unused_too: [usize; 10],
    locate_protocol: extern "efiapi" fn(*const Guid, *mut c_void, *mut *mut c_void) -> Status,
}

#[repr(C)]
#[derive(PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);

/// ACPI 2.0 and later: where the hardware tables start (D130).
const ACPI: Guid = Guid(
    0x8868_e871,
    0xe4f1,
    0x11d3,
    [0xbc, 0x22, 0x00, 0x80, 0xc7, 0x3c, 0x88, 0x81],
);
/// Memory the firmware keeps ACPI tables in.
const ACPI_TABLES: u32 = 9;

/// The firmware's screen ("graphics output protocol").
const GRAPHICS: Guid = Guid(
    0x9042_a9de,
    0x23dc,
    0x4a38,
    [0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a],
);

#[repr(C)]
struct Graphics {
    query_mode: usize,
    set_mode: usize,
    blt: usize,
    mode: *const GraphicsMode,
}

#[repr(C)]
struct GraphicsMode {
    max_mode: u32,
    mode: u32,
    info: *const ModeInfo,
    info_size: usize,
    base: u64,
    size: usize,
}

#[repr(C)]
struct ModeInfo {
    version: u32,
    width: u32,
    height: u32,
    format: u32,
    masks: [u32; 4],
    stride: u32,
}

const AT_ADDRESS: u32 = 2;
const BELOW: u32 = 1;
const LOADER_DATA: u32 = 2;

/// Memory kinds the kernel may use once the firmware has stepped back:
/// the firmware's own boot-time code and data, and free memory.
fn is_free(kind: u32) -> bool {
    matches!(kind, 3 | 4 | 7)
}

/// The firmware, while its boot services are still there.
pub struct Firmware {
    image: Handle,
    table: *mut SystemTable,
}

impl Firmware {
    /// # Safety
    /// `image` and `table` must be what the firmware passed to `efi_main`.
    pub unsafe fn new(image: Handle, table: *mut SystemTable) -> Self {
        Self { image, table }
    }

    fn boot(&self) -> &BootServices {
        // SAFETY: the firmware's table, valid until boot services end, which
        // `start_kernel` makes impossible to use this after.
        unsafe { &*(*self.table).boot }
    }

    /// Shows a line on the screen (and, in QEMU, the serial port).
    pub fn say(&self, text: &str) {
        let mut wide = [0u16; 160];
        // The last place stays zero: the end of the text.
        let room = wide.len() - 1;
        for (slot, c) in wide[..room]
            .iter_mut()
            .zip(text.chars().chain("\r\n".chars()))
        {
            *slot = if c.is_ascii() {
                c as u16
            } else {
                u16::from(b'?')
            };
        }
        // SAFETY: the firmware's console, valid while boot services are;
        // the text ends with a zero as it expects.
        unsafe {
            let out = (*self.table).console_out;
            ((*out).output_string)(out, wide.as_ptr());
        }
    }

    /// Takes `pages` pages at exactly `at`, or below `below` if `at` is
    /// `None`. Returns their address.
    fn take(&self, pages: usize, at: Option<u64>, below: u64) -> Option<u64> {
        let (how, mut address) = match at {
            Some(at) => (AT_ADDRESS, at),
            None => (BELOW, below - 1),
        };
        let status = (self.boot().allocate_pages)(how, LOADER_DATA, pages, &mut address);
        (status == SUCCESS).then_some(address)
    }

    /// Takes zeroed pages below 4 GB.
    fn take_zeroed(&self, pages: usize) -> Option<&'static mut [u64]> {
        let address = self.take(pages, None, 1 << 32)?;
        // SAFETY: the firmware just gave us these pages, and it maps the
        // first 4 GB at their own addresses. Nothing else uses them.
        let words = unsafe {
            core::slice::from_raw_parts_mut(address as *mut u64, pages * PAGE as usize / 8)
        };
        words.fill(0);
        Some(words)
    }

    /// Puts the kernel where the plan says. The memory is taken from the
    /// firmware, so nothing else is there.
    pub fn place(&self, plan: &Plan, file: &[u8]) -> Result<(), &'static str> {
        let pages = ((plan.memory.end - plan.memory.start) / PAGE) as usize;
        self.take(pages, Some(plan.memory.start), 0)
            .ok_or("the firmware is using the memory MiniOS goes in (1 to 8 MB)")?;
        // SAFETY: just taken from the firmware, which maps it at its own
        // address; nothing else uses it.
        let memory = unsafe {
            core::slice::from_raw_parts_mut(
                plan.memory.start as *mut u8,
                (plan.memory.end - plan.memory.start) as usize,
            )
        };
        memory.fill(0);
        for part in plan.parts.iter().flatten() {
            let start = (part.at - plan.memory.start) as usize;
            let bytes = file
                .get(part.file.clone())
                .ok_or("the kernel file is damaged")?;
            memory
                .get_mut(start..start + bytes.len())
                .ok_or("the kernel file is damaged")?
                .copy_from_slice(bytes);
        }
        Ok(())
    }

    /// Page tables for the jump: the first 4 GB at their own addresses (where
    /// this loader runs) and at the kernel's addresses (`boot.s`).
    pub fn boot_tables(&self) -> Option<u64> {
        const PRESENT_WRITABLE: u64 = 0b11;
        const BIG: u64 = 1 << 7;
        let tables = self.take_zeroed(6)?;
        let base = tables.as_ptr() as u64;
        let (top, rest) = tables.split_at_mut(512);
        let (middle, bottom) = rest.split_at_mut(512);
        for (gb, entry) in middle.iter_mut().take(4).enumerate() {
            *entry = (base + (2 + gb as u64) * PAGE) | PRESENT_WRITABLE;
        }
        for (i, entry) in bottom.iter_mut().enumerate() {
            *entry = ((i as u64) << 21) | PRESENT_WRITABLE | BIG;
        }
        top[0] = (base + PAGE) | PRESENT_WRITABLE;
        top[511] = top[0];
        Some(base)
    }

    /// The screen as the firmware set it up, if it has one MiniOS can draw
    /// on: 32-bit pixels in memory (D112). The kernel checks it again.
    fn screen(&self) -> Screen {
        let mut found: *mut c_void = core::ptr::null_mut();
        let status = (self.boot().locate_protocol)(&GRAPHICS, core::ptr::null_mut(), &mut found);
        if status != SUCCESS || found.is_null() {
            return Screen::NONE;
        }
        // SAFETY: the firmware's own description of its screen, valid while
        // boot services are; each pointer checked before it is followed.
        unsafe {
            let mode = (*found.cast::<Graphics>()).mode;
            if mode.is_null() || (*mode).info.is_null() {
                return Screen::NONE;
            }
            let info = &*(*mode).info;
            // 0 and 1: red or blue first, 8 bits each. Others are not memory
            // MiniOS can draw on.
            if info.format > 1 {
                return Screen::NONE;
            }
            Screen {
                base: (*mode).base,
                size: (*mode).size as u64,
                width: u64::from(info.width),
                height: u64::from(info.height),
                stride: u64::from(info.stride),
                format: u64::from(info.format),
            }
        }
    }

    /// Where the firmware's hardware tables start (ACPI 2.0's RSDP), or 0.
    /// The kernel checks everything it finds there.
    fn rsdp(&self) -> u64 {
        // SAFETY: the firmware's own list of its tables, `table_entries`
        // long, valid while boot services are.
        unsafe {
            let table = &*self.table;
            if table.config.is_null() {
                return 0;
            }
            let entries = core::slice::from_raw_parts(table.config, table.table_entries.min(256));
            entries
                .iter()
                .find(|e| e.guid == ACPI)
                .map_or(0, |e| e.table as u64)
        }
    }

    /// Ends the firmware's boot services, tells the kernel which memory is
    /// free, and starts it. Only returns if the firmware refuses to step
    /// back.
    pub fn start_kernel(self, plan: &Plan, tables: u64) -> &'static str {
        let Some(handover) = self.take_zeroed(1) else {
            return "no memory for the handover";
        };
        // Room for the map with some to spare: getting it may grow it.
        let Some(map) = self.take_zeroed(16) else {
            return "no memory for the memory map";
        };
        let screen = self.screen();
        let rsdp = self.rsdp();
        let (mut size, mut key, mut entry_size, mut version) = (0, 0, 0, 0);
        let map_bytes = map.as_mut_ptr().cast::<u8>();
        // The map changes whenever the firmware does anything, and ending
        // boot services needs the latest. A second try is normal.
        let mut ended = false;
        for _ in 0..3 {
            size = 16 * PAGE as usize;
            let status = (self.boot().get_memory_map)(
                &mut size,
                map_bytes,
                &mut key,
                &mut entry_size,
                &mut version,
            );
            if status != SUCCESS || entry_size < 40 {
                return "the firmware gave no memory map";
            }
            if (self.boot().exit_boot_services)(self.image, key) == SUCCESS {
                ended = true;
                break;
            }
        }
        if !ended {
            return "the firmware would not step back";
        }
        // From here on, no firmware services: nothing to say anything with.
        let mut list = Handover::new();
        list.screen = screen;
        list.rsdp = rsdp;
        for at in (0..size).step_by(entry_size) {
            // SAFETY: the firmware filled `size` bytes of the map with
            // entries of `entry_size` bytes, at least 40 each.
            let field = |offset: usize| unsafe {
                map_bytes.add(at + offset).cast::<u64>().read_unaligned()
            };
            let kind = field(0) as u32;
            let (start, pages) = (field(8), field(24));
            let end = start.saturating_add(pages.saturating_mul(PAGE));
            if is_free(kind) {
                list.add(start, end);
            } else if kind == ACPI_TABLES {
                list.add_tables(start, end);
            }
        }
        // SAFETY: one page taken above, big enough, and not in `list`.
        unsafe { handover.as_mut_ptr().cast::<Handover>().write(list) };
        // SAFETY: the kernel is in place and checked (`plan`), the tables
        // map this code and the kernel, and boot services are over, so
        // nothing else runs. The kernel expects interrupts off and the
        // handover's address in rdi (`boot.s`).
        unsafe {
            asm!(
                "cli",
                "mov cr3, {tables}",
                "jmp {entry}",
                tables = in(reg) tables,
                entry = in(reg) plan.entry,
                in("rdi") handover.as_ptr(),
                options(noreturn),
            );
        }
    }
}
