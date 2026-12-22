//! Finds the data section of an SD card from its partition table (D90).
//! The first section holds the boot files; programs get only the second,
//! which must be FAT32, inside the card, and overlap nothing else. The
//! table comes from the card, so every field is checked.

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
}
