//! Builds small FAT32 disk images: the kernel's memory disk, and disks for
//! tests. Not part of the reader; needs `std`.
use std::collections::BTreeMap;

use crate::SECTOR;

const RESERVED: u32 = 32;
const ROOT: u32 = 2;

/// What goes in a folder: files by name, and folders by name.
#[derive(Default)]
struct Folder {
    files: BTreeMap<String, Vec<u8>>,
    folders: BTreeMap<String, Folder>,
}

/// A FAT32 disk of `sectors` sectors, one sector per cluster, holding
/// `files`. Paths look like `DOCS/NOTE.TXT`; names must be short (8.3).
pub fn image(sectors: u32, files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut top = Folder::default();
    for (path, bytes) in files {
        let parts: Vec<&str> = path.split('/').collect();
        let (name, folders) = parts.split_last().expect("empty path");
        let mut here = &mut top;
        for f in folders {
            here = here.folders.entry(f.to_uppercase()).or_default();
        }
        here.files.insert(name.to_uppercase(), bytes.to_vec());
    }
    let fat_sectors = (sectors / (SECTOR as u32 / 4)) + 1;
    let data_start = RESERVED + fat_sectors;
    let clusters = sectors - data_start;
    let mut disk = Disk {
        bytes: vec![0; sectors as usize * SECTOR],
        fat: vec![0; (clusters + 2) as usize],
        next_free: ROOT,
        data_start,
    };
    disk.fat[0] = 0x0FFF_FFF8;
    disk.fat[1] = 0x0FFF_FFFF;
    let root = disk.take(top.clusters());
    assert_eq!(root, ROOT);
    disk.write_folder(ROOT, 0, &top);

    let b = &mut disk.bytes;
    b[0..3].copy_from_slice(&[0xEB, 0x58, 0x90]);
    b[3..11].copy_from_slice(b"MINIOS  ");
    b[11..13].copy_from_slice(&(SECTOR as u16).to_le_bytes());
    b[13] = 1;
    b[14..16].copy_from_slice(&(RESERVED as u16).to_le_bytes());
    b[16] = 1;
    b[21] = 0xF8;
    b[32..36].copy_from_slice(&sectors.to_le_bytes());
    b[36..40].copy_from_slice(&fat_sectors.to_le_bytes());
    b[44..48].copy_from_slice(&ROOT.to_le_bytes());
    b[66] = 0x29;
    b[71..82].copy_from_slice(b"MINIOS DISK");
    b[82..90].copy_from_slice(b"FAT32   ");
    b[510] = 0x55;
    b[511] = 0xAA;
    let fat_at = RESERVED as usize * SECTOR;
    for (i, e) in disk.fat.iter().enumerate() {
        disk.bytes[fat_at + i * 4..fat_at + i * 4 + 4].copy_from_slice(&e.to_le_bytes());
    }
    disk.bytes
}

impl Folder {
    /// How many clusters its entries take, `.` and `..` included.
    fn clusters(&self) -> usize {
        let entries = 2 + self.files.len() + self.folders.len();
        (entries * 32).div_ceil(SECTOR)
    }
}

struct Disk {
    bytes: Vec<u8>,
    fat: Vec<u32>,
    next_free: u32,
    data_start: u32,
}

impl Disk {
    /// Takes `n` clusters in a row and chains them. Returns the first.
    fn take(&mut self, n: usize) -> u32 {
        let first = self.next_free;
        for i in 0..n as u32 {
            let c = first + i;
            self.fat[c as usize] = if i + 1 == n as u32 {
                0x0FFF_FFFF
            } else {
                c + 1
            };
        }
        self.next_free += n as u32;
        assert!(
            (self.next_free as usize) <= self.fat.len(),
            "disk too small"
        );
        first
    }

    fn at(&self, cluster: u32) -> usize {
        (self.data_start + cluster - 2) as usize * SECTOR
    }

    fn write_folder(&mut self, me: u32, parent: u32, folder: &Folder) {
        let mut entries = vec![entry(".", true, me, 0), entry("..", true, parent, 0)];
        for (name, sub) in &folder.folders {
            let c = self.take(sub.clusters());
            self.write_folder(c, if me == ROOT { 0 } else { me }, sub);
            entries.push(entry(name, true, c, 0));
        }
        for (name, bytes) in &folder.files {
            let c = if bytes.is_empty() {
                0
            } else {
                self.take(bytes.len().div_ceil(SECTOR))
            };
            if c != 0 {
                let at = self.at(c);
                self.bytes[at..at + bytes.len()].copy_from_slice(bytes);
            }
            entries.push(entry(name, false, c, bytes.len() as u32));
        }
        let at = self.at(me);
        for (i, e) in entries.iter().enumerate() {
            self.bytes[at + i * 32..at + i * 32 + 32].copy_from_slice(e);
        }
    }
}

fn entry(name: &str, folder: bool, cluster: u32, size: u32) -> [u8; 32] {
    let mut e = [b' '; 32];
    let (base, ext) = match name {
        "." | ".." => (name, ""),
        _ => name.split_once('.').unwrap_or((name, "")),
    };
    assert!(
        base.len() <= 8 && ext.len() <= 3,
        "{name} is not a short name"
    );
    e[..base.len()].copy_from_slice(base.as_bytes());
    e[8..8 + ext.len()].copy_from_slice(ext.as_bytes());
    e[11..].fill(0);
    e[11] = if folder { 0x10 } else { 0x20 };
    e[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
    e[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
    e[28..32].copy_from_slice(&size.to_le_bytes());
    e
}

/// How big a card image is: above 2 GB, so that it counts as a modern
/// (SDHC) card, which is all MiniOS reads (D93). Written as a sparse file,
/// so the empty space takes no room.
pub const CARD_BYTES: u64 = 4 << 30;
/// Where the boot and data sections start, in blocks, and their length.
pub const BOOT_START: u32 = 2048;
pub const DATA_START: u32 = 4096;
pub const SECTION: u32 = 2048;
/// The partition type for FAT32 with block numbers.
pub const FAT32: u8 = 0x0c;

/// A partition table (MBR) with these entries: type, first block, blocks.
pub fn partition_table(entries: &[(u8, u32, u32)]) -> [u8; SECTOR] {
    let mut table = [0; SECTOR];
    for (i, &(kind, start, count)) in entries.iter().take(4).enumerate() {
        let at = 446 + 16 * i;
        table[at + 4] = kind;
        table[at + 8..at + 12].copy_from_slice(&start.to_le_bytes());
        table[at + 12..at + 16].copy_from_slice(&count.to_le_bytes());
    }
    table[510] = 0x55;
    table[511] = 0xaa;
    table
}

/// Writes a card image: `table` in block 0, then each piece at its block.
pub fn write_card(
    path: &std::path::Path,
    table: &[u8; SECTOR],
    pieces: &[(u32, &[u8])],
) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let mut file = std::fs::File::create(path)?;
    file.set_len(CARD_BYTES)?;
    file.write_all(table)?;
    for &(block, bytes) in pieces {
        file.seek(SeekFrom::Start(u64::from(block) * SECTOR as u64))?;
        file.write_all(bytes)?;
    }
    Ok(())
}

/// The demo card: boot files in the first section, the files programs may
/// read in the second.
pub fn demo_card(path: &std::path::Path) -> std::io::Result<()> {
    let boot = image(SECTION, &[("CONFIG.TXT", b"kernel=kernel8.img\n")]);
    let data = image(
        SECTION,
        &[
            ("README.TXT", b"files on the SD card\n"),
            (
                "DOCS/NOTE.TXT",
                b"this note lives on the SD card, in DOCS\n",
            ),
            (
                "SECRET/KEY.TXT",
                b"only the whole-card ticket reaches this\n",
            ),
        ],
    );
    let table = partition_table(&[(FAT32, BOOT_START, SECTION), (FAT32, DATA_START, SECTION)]);
    write_card(path, &table, &[(BOOT_START, &boot), (DATA_START, &data)])
}
