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

/// The PC's disk (D126): a GPT partition table, the firmware's boot
/// partition, then MiniOS's own. Block numbers and sizes, in 512-byte
/// blocks. The boot partition is big enough that the firmware reads it as
/// FAT32, which needs at least 65,525 clusters.
pub const PC_BOOT_START: u64 = 2048;
pub const PC_BOOT_BLOCKS: u64 = 69_632;
pub const PC_DATA_START: u64 = PC_BOOT_START + PC_BOOT_BLOCKS;
pub const PC_DATA_BLOCKS: u64 = 2048;
/// Room after the data partition for the backup table, rounded up.
pub const PC_DISK_BLOCKS: u64 = PC_DATA_START + PC_DATA_BLOCKS + 2048;
/// GPT's fixed table size: 128 entries of 128 bytes, 32 blocks.
const GPT_ENTRIES: u64 = 128;
const GPT_ENTRY: u64 = 128;
const GPT_TABLE_BLOCKS: u64 = GPT_ENTRIES * GPT_ENTRY / SECTOR as u64;

/// The firmware's boot partition ("EFI System Partition").
pub const BOOT_TYPE: [u8; 16] = guid(0xc12a_7328, 0xf81f, 0x11d2, 0xba4b_00a0_c93e_c93b);
/// MiniOS's own partition: chosen for MiniOS, on no list.
pub const MINIOS_TYPE: [u8; 16] = guid(0x4acd_f21c, 0xd4f6, 0x46ef, 0xb3e0_bae4_62a6_66ad);
const DISK_ID: [u8; 16] = guid(0x4dc9_d5c7, 0x63c4, 0x4c88, 0xa485_276e_416d_e95e);
const BOOT_ID: [u8; 16] = guid(0x429a_4cfc, 0xf6fd, 0x44fb, 0x8a77_2986_7db5_0783);
const DATA_ID: [u8; 16] = guid(0x429a_4cfc, 0xf6fd, 0x44fb, 0x8a77_2986_7db5_0784);

/// A GUID as GPT stores it: the first three parts little-endian, the
/// last big-endian.
pub const fn guid(a: u32, b: u16, c: u16, d: u64) -> [u8; 16] {
    let (a, b, c, d) = (
        a.to_le_bytes(),
        b.to_le_bytes(),
        c.to_le_bytes(),
        d.to_be_bytes(),
    );
    [
        a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d[0], d[1], d[2], d[3], d[4], d[5], d[6],
        d[7],
    ]
}

/// The CRC-32 GPT uses (the one zip files use).
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0_u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// One GPT entry: its type, its own ID, and its first and last block.
pub type GptPartition = ([u8; 16], [u8; 16], u64, u64);

/// The blocks of a GPT disk of `blocks` blocks with these partitions:
/// block 0 (the protective MBR), the primary header and table (blocks 1 to
/// 33), and the backup table and header at the end, each with its block
/// number.
pub fn gpt(blocks: u64, partitions: &[GptPartition]) -> Vec<(u64, Vec<u8>)> {
    let mut table = vec![0_u8; (GPT_ENTRIES * GPT_ENTRY) as usize];
    for (i, (kind, id, first, last)) in partitions.iter().enumerate() {
        let e = &mut table[i * GPT_ENTRY as usize..][..GPT_ENTRY as usize];
        e[0..16].copy_from_slice(kind);
        e[16..32].copy_from_slice(id);
        e[32..40].copy_from_slice(&first.to_le_bytes());
        e[40..48].copy_from_slice(&last.to_le_bytes());
    }
    let table_crc = crc32(&table);
    let first_usable = 2 + GPT_TABLE_BLOCKS;
    let last_usable = blocks - 2 - GPT_TABLE_BLOCKS;
    let header = |me: u64, other: u64, table_at: u64| {
        let mut h = vec![0_u8; SECTOR];
        h[0..8].copy_from_slice(b"EFI PART");
        h[8..12].copy_from_slice(&0x0001_0000_u32.to_le_bytes());
        h[12..16].copy_from_slice(&92_u32.to_le_bytes());
        h[24..32].copy_from_slice(&me.to_le_bytes());
        h[32..40].copy_from_slice(&other.to_le_bytes());
        h[40..48].copy_from_slice(&first_usable.to_le_bytes());
        h[48..56].copy_from_slice(&last_usable.to_le_bytes());
        h[56..72].copy_from_slice(&DISK_ID);
        h[72..80].copy_from_slice(&table_at.to_le_bytes());
        h[80..84].copy_from_slice(&(GPT_ENTRIES as u32).to_le_bytes());
        h[84..88].copy_from_slice(&(GPT_ENTRY as u32).to_le_bytes());
        h[88..92].copy_from_slice(&table_crc.to_le_bytes());
        let crc = crc32(&h[..92]);
        h[16..20].copy_from_slice(&crc.to_le_bytes());
        h
    };
    let protective = partition_table(&[(0xee, 1, u32::try_from(blocks - 1).unwrap_or(u32::MAX))]);
    let backup_table = blocks - 1 - GPT_TABLE_BLOCKS;
    vec![
        (0, protective.to_vec()),
        (1, header(1, blocks - 1, 2)),
        (2, table.clone()),
        (backup_table, table),
        (blocks - 1, header(blocks - 1, 1, backup_table)),
    ]
}

/// The PC's disk image (D126): `boot` files in the boot partition (the
/// loader at `EFI/BOOT/BOOTX64.EFI`), `data` files in MiniOS's partition.
/// Sparse, so the empty space takes no room.
pub fn pc_disk(
    path: &std::path::Path,
    boot: &[(&str, &[u8])],
    data: &[(&str, &[u8])],
) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let as_u32 = |n: u64| u32::try_from(n).expect("small disk");
    let boot = image(as_u32(PC_BOOT_BLOCKS), boot);
    let data = image(as_u32(PC_DATA_BLOCKS), data);
    let mut file = std::fs::File::create(path)?;
    file.set_len(PC_DISK_BLOCKS * SECTOR as u64)?;
    let table = gpt(
        PC_DISK_BLOCKS,
        &[
            (BOOT_TYPE, BOOT_ID, PC_BOOT_START, PC_DATA_START - 1),
            (
                MINIOS_TYPE,
                DATA_ID,
                PC_DATA_START,
                PC_DATA_START + PC_DATA_BLOCKS - 1,
            ),
        ],
    );
    for (block, bytes) in table
        .iter()
        .map(|(b, bytes)| (*b, bytes.as_slice()))
        .chain([
            (PC_BOOT_START, boot.as_slice()),
            (PC_DATA_START, data.as_slice()),
        ])
    {
        // Only blocks with something in them: the rest stays a hole.
        for (i, chunk) in bytes.chunks(SECTOR).enumerate() {
            if chunk.iter().any(|&b| b != 0) {
                file.seek(SeekFrom::Start((block + i as u64) * SECTOR as u64))?;
                file.write_all(chunk)?;
            }
        }
    }
    Ok(())
}

/// The files programs may read on the PC's disk.
pub const PC_DATA_FILES: &[(&str, &[u8])] = &[
    ("README.TXT", b"files on the PC's disk\n"),
    (
        "DOCS/NOTE.TXT",
        b"this note lives on the PC's disk, in DOCS\n",
    ),
    (
        "SECRET/KEY.TXT",
        b"only the whole-disk ticket reaches this\n",
    ),
];
