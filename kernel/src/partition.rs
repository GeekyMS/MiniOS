//! Finds the section of a disk programs may read. On the Pi's SD card
//! (D90), from its old-style table: the first section holds the boot files;
//! programs get only the second, which must be FAT32, inside the card, and
//! overlap nothing else. On the PC's disk (D126), from its GPT table: the
//! one MiniOS partition. Tables come from the disk, so every field is
//! checked.

pub const BLOCK: usize = 512;

/// Blocks `first .. first + count` of the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Section {
    pub first: u64,
    pub count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableError {
    /// Block 0 is not a partition table.
    NoTable,
    /// An entry's flag byte is neither 0 nor 0x80.
    BadEntry,
    /// There is no second section.
    NoData,
    /// The second section is not FAT32.
    NotFat32,
    /// The second section runs past the end of the card, or covers block 0.
    OutsideCard,
    /// The second section overlaps another one.
    Overlaps,
    /// A GPT disk's header is damaged or makes no sense (D126).
    BadHeader,
    /// A GPT disk's header or table does not match its checksum.
    BadChecksum,
    /// A GPT disk with more than one MiniOS partition.
    TwoData,
    /// A block of the table could not be read.
    Unreadable,
}

/// FAT32, with block numbers (0x0c) or the older cylinder form (0x0b).
const FAT32: [u8; 2] = [0x0b, 0x0c];
const DATA: usize = 1;

/// The data section of a card of `card_blocks` blocks whose block 0 is
/// `table`.
pub fn data_section(table: &[u8; BLOCK], card_blocks: u64) -> Result<Section, TableError> {
    if table[510..] != [0x55, 0xaa] {
        return Err(TableError::NoTable);
    }
    let mut entries = [(0_u8, Section { first: 0, count: 0 }); 4];
    for (i, entry) in entries.iter_mut().enumerate() {
        let at = 446 + 16 * i;
        if !matches!(table[at], 0 | 0x80) {
            return Err(TableError::BadEntry);
        }
        let word =
            |o: usize| u32::from_le_bytes([table[o], table[o + 1], table[o + 2], table[o + 3]]);
        *entry = (
            table[at + 4],
            Section {
                first: u64::from(word(at + 8)),
                count: u64::from(word(at + 12)),
            },
        );
    }
    let (kind, data) = entries[DATA];
    if kind == 0 || data.count == 0 {
        return Err(TableError::NoData);
    }
    if !FAT32.contains(&kind) {
        return Err(TableError::NotFat32);
    }
    // Both numbers are below 2^32, so the sum cannot overflow.
    if data.first == 0 || data.first + data.count > card_blocks {
        return Err(TableError::OutsideCard);
    }
    let overlaps = entries
        .iter()
        .enumerate()
        .filter(|&(i, &(kind, other))| i != DATA && kind != 0 && other.count != 0)
        .any(|(_, &(_, other))| {
            data.first < other.first + other.count && other.first < data.first + data.count
        });
    if overlaps {
        return Err(TableError::Overlaps);
    }
    Ok(data)
}

/// Reads one block of the disk, or fails.
pub type ReadBlock<'a> = dyn FnMut(u64, &mut [u8; BLOCK]) -> Result<(), ()> + 'a;

/// MiniOS's own partition type on a GPT disk (D126), as stored.
pub const MINIOS_TYPE: [u8; 16] = [
    0x1c, 0xf2, 0xcd, 0x4a, 0xf6, 0xd4, 0xef, 0x46, 0xb3, 0xe0, 0xba, 0xe4, 0x62, 0xa6, 0x66, 0xad,
];
/// The most GPT entries read, and their size: the usual table, 32 blocks.
const GPT_MAX_ENTRIES: u32 = 128;
const GPT_ENTRY: usize = 128;

/// The CRC-32 GPT uses, continued from `crc` (start with 0).
fn crc32(crc: u32, bytes: &[u8]) -> u32 {
    let mut crc = !crc;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

fn le64(b: &[u8], at: usize) -> u64 {
    let mut word = [0; 8];
    word.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(word)
}

fn le32(b: &[u8], at: usize) -> u32 {
    let mut word = [0; 4];
    word.copy_from_slice(&b[at..at + 4]);
    u32::from_le_bytes(word)
}

/// MiniOS's partition on a GPT disk of `disk_blocks` blocks (D126), read
/// through `read`. Everything comes from the disk, so every field is
/// checked: the protective MBR, the header and its checksum, the table and
/// its checksum, and that partitions lie in the usable blocks and overlap
/// nothing. Exactly one MiniOS partition is accepted. The backup copy at
/// the end of the disk is not read: a damaged primary is refused, not
/// repaired.
pub fn gpt_data_section(read: &mut ReadBlock, disk_blocks: u64) -> Result<Section, TableError> {
    let mut block = [0; BLOCK];
    read(0, &mut block).map_err(|()| TableError::Unreadable)?;
    // The protective MBR: one entry, of type 0xee, from block 1.
    if block[510..] != [0x55, 0xaa] {
        return Err(TableError::NoTable);
    }
    if block[446 + 4] != 0xee || le32(&block, 446 + 8) != 1 {
        return Err(TableError::NoTable);
    }
    read(1, &mut block).map_err(|()| TableError::Unreadable)?;
    let header = block;
    let size = le32(&header, 12) as usize;
    if &header[0..8] != b"EFI PART"
        || le32(&header, 8) != 0x0001_0000
        || !(92..=BLOCK).contains(&size)
    {
        return Err(TableError::BadHeader);
    }
    let mut zeroed = header;
    zeroed[16..20].fill(0);
    if crc32(0, &zeroed[..size]) != le32(&header, 16) {
        return Err(TableError::BadChecksum);
    }
    let (me, first_usable, last_usable) = (le64(&header, 24), le64(&header, 40), le64(&header, 48));
    let (table_at, count, entry_size) = (le64(&header, 72), le32(&header, 80), le32(&header, 84));
    let table_blocks = u64::from(count) * GPT_ENTRY as u64 / BLOCK as u64;
    // Small numbers once these hold, so nothing below can overflow.
    if me != 1
        || entry_size as usize != GPT_ENTRY
        || !(1..=GPT_MAX_ENTRIES).contains(&count)
        || !(u64::from(count) * GPT_ENTRY as u64).is_multiple_of(BLOCK as u64)
        || table_at < 2
        || table_at >= disk_blocks
        || table_at + table_blocks > first_usable
        || first_usable > last_usable
        || last_usable >= disk_blocks
    {
        return Err(TableError::BadHeader);
    }
    let mut found: [Section; GPT_MAX_ENTRIES as usize] = [Section { first: 0, count: 0 }; 128];
    let mut used = 0;
    let mut data = None;
    let mut crc = 0;
    for b in 0..table_blocks {
        read(table_at + b, &mut block).map_err(|()| TableError::Unreadable)?;
        crc = crc32(crc, &block);
        for entry in block.as_chunks::<GPT_ENTRY>().0 {
            if entry[0..16].iter().all(|&x| x == 0) {
                continue;
            }
            let (first, last) = (le64(entry, 32), le64(entry, 40));
            if first > last || first < first_usable || last > last_usable {
                return Err(TableError::OutsideCard);
            }
            let section = Section {
                first,
                count: last - first + 1,
            };
            if found[..used].iter().any(|o| {
                section.first < o.first + o.count && o.first < section.first + section.count
            }) {
                return Err(TableError::Overlaps);
            }
            found[used] = section;
            used += 1;
            if entry[0..16] == MINIOS_TYPE {
                if data.is_some() {
                    return Err(TableError::TwoData);
                }
                data = Some(section);
            }
        }
    }
    if crc != le32(&header, 88) {
        return Err(TableError::BadChecksum);
    }
    data.ok_or(TableError::NoData)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(entries: &[(u8, u32, u32)]) -> [u8; BLOCK] {
        let mut t = [0; BLOCK];
        for (i, &(kind, first, count)) in entries.iter().enumerate() {
            let at = 446 + 16 * i;
            t[at + 4] = kind;
            t[at + 8..at + 12].copy_from_slice(&first.to_le_bytes());
            t[at + 12..at + 16].copy_from_slice(&count.to_le_bytes());
        }
        t[510] = 0x55;
        t[511] = 0xaa;
        t
    }

    const CARD: u64 = 8192 * 1024;

    #[test]
    fn the_second_section_is_the_data_section() {
        let t = table(&[(0x0c, 2048, 2048), (0x0c, 4096, 2048)]);
        let s = data_section(&t, CARD).unwrap();
        assert_eq!(
            s,
            Section {
                first: 4096,
                count: 2048
            }
        );
        // Right up to the last block of the card.
        let t = table(&[(0x0c, 2048, 2048), (0x0b, 4096, (CARD - 4096) as u32)]);
        assert!(data_section(&t, CARD).is_ok());
    }

    #[test]
    fn bad_tables_are_refused() {
        let good = table(&[(0x0c, 2048, 2048), (0x0c, 4096, 2048)]);
        let mut no_mark = good;
        no_mark[511] = 0;
        assert_eq!(data_section(&no_mark, CARD), Err(TableError::NoTable));
        let mut bad_flag = good;
        bad_flag[446 + 16 * 3] = 0x7f;
        assert_eq!(data_section(&bad_flag, CARD), Err(TableError::BadEntry));
        type Entries<'a> = &'a [(u8, u32, u32)];
        let cases: &[(Entries, TableError)] = &[
            (&[(0x0c, 2048, 2048)], TableError::NoData),
            (&[(0x0c, 2048, 2048), (0x0c, 4096, 0)], TableError::NoData),
            (
                &[(0x0c, 2048, 2048), (0x83, 4096, 2048)],
                TableError::NotFat32,
            ),
            (
                &[(0x0c, 2048, 2048), (0x0c, 0, 2048)],
                TableError::OutsideCard,
            ),
            (
                &[(0x0c, 2048, 2048), (0x0c, (CARD - 10) as u32, 11)],
                TableError::OutsideCard,
            ),
            (
                &[(0x0c, 2048, 2048), (0x0c, u32::MAX, u32::MAX)],
                TableError::OutsideCard,
            ),
            // Over the boot section, from either side, or inside it.
            (
                &[(0x0c, 2048, 2048), (0x0c, 1024, 2048)],
                TableError::Overlaps,
            ),
            (
                &[(0x0c, 2048, 2048), (0x0c, 4095, 10)],
                TableError::Overlaps,
            ),
            (
                &[(0x0c, 2048, 2048), (0x0c, 3000, 10)],
                TableError::Overlaps,
            ),
            (&[(0x0c, 2048, 2048), (0x0c, 1, 8192)], TableError::Overlaps),
            // Over a third or fourth section.
            (
                &[(0x0c, 2048, 2048), (0x0c, 4096, 2048), (0x83, 5000, 10)],
                TableError::Overlaps,
            ),
            (
                &[(0, 0, 0), (0x0c, 4096, 2048), (0, 0, 0), (0x07, 6143, 1)],
                TableError::Overlaps,
            ),
        ];
        for &(entries, expected) in cases {
            assert_eq!(
                data_section(&table(entries), CARD),
                Err(expected),
                "{entries:?}"
            );
        }
    }

    #[test]
    fn random_tables_never_give_a_section_outside_the_rules() {
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for round in 0..100_000 {
            let mut t = table(&[(0x0c, 2048, 2048), (0x0c, 4096, 2048)]);
            // Damage a few bytes of the entries, or all of them.
            for _ in 0..(1 + round % 8) {
                let at = if round % 3 == 0 {
                    (next() % BLOCK as u64) as usize
                } else {
                    446 + (next() % 64) as usize
                };
                t[at] = next() as u8;
            }
            let card = next() % (CARD * 2);
            if let Ok(s) = data_section(&t, card) {
                assert!(s.first >= 1 && s.count >= 1 && s.first + s.count <= card);
                let boot_first = u64::from(u32::from_le_bytes(t[454..458].try_into().unwrap()));
                let boot_count = u64::from(u32::from_le_bytes(t[458..462].try_into().unwrap()));
                if t[450] != 0 && boot_count != 0 {
                    assert!(s.first + s.count <= boot_first || boot_first + boot_count <= s.first);
                }
            }
        }
    }

    mod gpt {
        use super::super::*;
        use minios_fat::make;

        const BLOCKS: u64 = 4096;

        /// A disk with a boot partition and a MiniOS one.
        fn disk(parts: &[make::GptPartition]) -> Vec<u8> {
            let mut d = vec![0; BLOCKS as usize * BLOCK];
            for (b, bytes) in make::gpt(BLOCKS, parts) {
                d[b as usize * BLOCK..][..bytes.len()].copy_from_slice(&bytes);
            }
            d
        }

        fn good() -> Vec<u8> {
            disk(&[
                (make::BOOT_TYPE, [1; 16], 2048, 3071),
                (make::MINIOS_TYPE, [2; 16], 3072, 4000),
            ])
        }

        fn section(d: &[u8], blocks: u64) -> Result<Section, TableError> {
            gpt_data_section(
                &mut |b, out| {
                    let at = usize::try_from(b).map_err(|_| ())? * BLOCK;
                    out.copy_from_slice(d.get(at..at + BLOCK).ok_or(())?);
                    Ok(())
                },
                blocks,
            )
        }

        /// Recomputes both checksums after a change, so that the change
        /// itself is what gets tested.
        fn reseal(d: &mut [u8]) {
            let h = BLOCK;
            let count = le32(d, h + 80) as usize;
            let table = (le64(d, h + 72) as usize).saturating_mul(BLOCK);
            if let Some(t) = d.get(table..table.saturating_add(count * GPT_ENTRY)) {
                let crc = crc32(0, t);
                d[h + 88..h + 92].copy_from_slice(&crc.to_le_bytes());
            }
            let size = (le32(d, h + 12) as usize).clamp(92, BLOCK);
            d[h + 16..h + 20].fill(0);
            let crc = crc32(0, &d[h..h + size]);
            d[h + 16..h + 20].copy_from_slice(&crc.to_le_bytes());
        }

        #[test]
        fn the_minios_partition_is_found_on_a_good_disk() {
            assert_eq!(crc32(0, b"123456789"), 0xcbf4_3926);
            assert_eq!(make::crc32(b"123456789"), 0xcbf4_3926);
            assert_eq!(MINIOS_TYPE, make::MINIOS_TYPE);
            assert_eq!(
                section(&good(), BLOCKS),
                Ok(Section {
                    first: 3072,
                    count: 929
                })
            );
            // The image MiniOS really boots from.
            let path = std::env::temp_dir().join(format!("minios-gpt-{}.img", std::process::id()));
            make::pc_disk(
                &path,
                &[("EFI/BOOT/BOOTX64.EFI", b"x")],
                make::PC_DATA_FILES,
            )
            .unwrap();
            let image = std::fs::read(&path).unwrap();
            std::fs::remove_file(&path).unwrap();
            assert_eq!(
                section(&image, make::PC_DISK_BLOCKS),
                Ok(Section {
                    first: make::PC_DATA_START,
                    count: make::PC_DATA_BLOCKS
                })
            );
        }

        #[test]
        fn broken_gpt_tables_are_refused() {
            use TableError::*;
            type Change = fn(&mut Vec<u8>);
            let cases: &[(&str, Change, bool, TableError)] = &[
                ("no MBR mark", |d| d[511] = 0, false, NoTable),
                ("MBR not protective", |d| d[446 + 4] = 0x0c, false, NoTable),
                ("MBR not from block 1", |d| d[446 + 8] = 2, false, NoTable),
                ("not EFI PART", |d| d[BLOCK] = b'X', true, BadHeader),
                ("another revision", |d| d[BLOCK + 10] = 2, true, BadHeader),
                ("header too short", |d| d[BLOCK + 12] = 91, true, BadHeader),
                ("header too long", |d| d[BLOCK + 13] = 2, true, BadHeader),
                ("header changed", |d| d[BLOCK + 40] ^= 1, false, BadChecksum),
                (
                    "table changed",
                    |d| d[2 * BLOCK + 40] ^= 1,
                    false,
                    BadChecksum,
                ),
                ("not at block 1", |d| d[BLOCK + 24] = 2, true, BadHeader),
                (
                    "entries of 256 bytes",
                    |d| d[BLOCK + 85] = 1,
                    true,
                    BadHeader,
                ),
                (
                    "no entries",
                    |d| d[BLOCK + 80..BLOCK + 84].fill(0),
                    true,
                    BadHeader,
                ),
                ("129 entries", |d| d[BLOCK + 80] = 129, true, BadHeader),
                (
                    "a part block of entries",
                    |d| d[BLOCK + 80] = 3,
                    true,
                    BadHeader,
                ),
                (
                    "table over the header",
                    |d| d[BLOCK + 72] = 1,
                    true,
                    BadHeader,
                ),
                (
                    "table in usable blocks",
                    |d| d[BLOCK + 40] = 20,
                    true,
                    BadHeader,
                ),
                (
                    "usable blocks backwards",
                    |d| d[BLOCK + 48..BLOCK + 56].copy_from_slice(&10_u64.to_le_bytes()),
                    true,
                    BadHeader,
                ),
                (
                    "usable blocks past the disk",
                    |d| d[BLOCK + 48..BLOCK + 56].copy_from_slice(&BLOCKS.to_le_bytes()),
                    true,
                    BadHeader,
                ),
                (
                    "table past the disk",
                    |d| d[BLOCK + 72..BLOCK + 80].copy_from_slice(&u64::MAX.to_le_bytes()),
                    true,
                    BadHeader,
                ),
                (
                    "partition ends before it starts",
                    |d| d[2 * BLOCK + 128 + 40..][..8].copy_from_slice(&3000_u64.to_le_bytes()),
                    true,
                    OutsideCard,
                ),
                (
                    "partition over the table",
                    |d| d[2 * BLOCK + 128 + 32..][..8].copy_from_slice(&2_u64.to_le_bytes()),
                    true,
                    OutsideCard,
                ),
                (
                    "partition past the usable blocks",
                    |d| d[2 * BLOCK + 128 + 40..][..8].copy_from_slice(&(BLOCKS - 1).to_le_bytes()),
                    true,
                    OutsideCard,
                ),
                (
                    "partitions overlap",
                    |d| d[2 * BLOCK + 40..][..8].copy_from_slice(&3072_u64.to_le_bytes()),
                    true,
                    Overlaps,
                ),
                (
                    "two MiniOS partitions",
                    |d| d.copy_within(2 * BLOCK + 128..2 * BLOCK + 144, 2 * BLOCK),
                    true,
                    TwoData,
                ),
                (
                    "no MiniOS partition",
                    |d| d[2 * BLOCK + 128] ^= 1,
                    true,
                    NoData,
                ),
            ];
            for (what, change, reseal_it, expected) in cases {
                let mut d = good();
                change(&mut d);
                if *reseal_it {
                    reseal(&mut d);
                }
                assert_eq!(section(&d, BLOCKS), Err(*expected), "{what}");
            }
            // A disk smaller than its table says.
            assert_eq!(section(&good(), 3000), Err(BadHeader));
            // A block that cannot be read.
            let d = good();
            let failing = gpt_data_section(
                &mut |b, out| {
                    if b == 5 {
                        return Err(());
                    }
                    out.copy_from_slice(&d[b as usize * BLOCK..][..BLOCK]);
                    Ok(())
                },
                BLOCKS,
            );
            assert_eq!(failing, Err(Unreadable));
        }

        /// Random damage, resealed or not: never a panic, and anything
        /// accepted lies inside the disk's usable blocks.
        #[test]
        fn damaged_gpt_tables_never_give_a_partition_outside_the_disk() {
            let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            };
            for round in 0..5000 {
                let mut d = good();
                for _ in 0..1 + next() % 4 {
                    let at = (next() % (34 * BLOCK as u64)) as usize;
                    d[at] = next() as u8;
                }
                if round % 2 == 0 {
                    reseal(&mut d);
                }
                if let Ok(s) = section(&d, BLOCKS) {
                    assert!(s.first >= 34 && s.first + s.count <= BLOCKS - 33, "{s:?}");
                }
            }
        }
    }
}
