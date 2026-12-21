//! A read-only FAT32 reader (D82, D83). Every disk is treated as hostile:
//! each number read from it is checked before use, every walk along a
//! chain of clusters is bounded, and nothing here can panic on bad data.
#![cfg_attr(not(feature = "make"), no_std)]
#![forbid(unsafe_code)]

#[cfg(feature = "make")]
pub mod make;

pub const SECTOR: usize = 512;
/// The longest path accepted, in bytes.
pub const MAX_PATH: usize = 255;
/// The longest name: 8 characters, a dot and 3 more.
pub const MAX_NAME: usize = 12;

const ENTRY: usize = 32;
const FAT_ENTRIES_PER_SECTOR: u32 = (SECTOR / 4) as u32;
const END_OF_CHAIN: u32 = 0x0FFF_FFF8;
const ATTR_LONG_NAME: u8 = 0x0F;
const ATTR_VOLUME: u8 = 0x08;
const ATTR_FOLDER: u8 = 0x10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The disk could not be read.
    Disk,
    /// Not a FAT32 disk this reader accepts.
    NotFat32,
    /// The disk contradicts itself.
    Corrupt,
    NotFound,
    NotAFolder,
    NotAFile,
    /// Empty, too long, `.`, `..`, or an empty part.
    BadPath,
}

/// Where the sectors come from.
pub trait Disk {
    fn read(&mut self, sector: u32, out: &mut [u8; SECTOR]) -> Result<(), Error>;
}

/// A disk held in memory.
impl Disk for &[u8] {
    fn read(&mut self, sector: u32, out: &mut [u8; SECTOR]) -> Result<(), Error> {
        let start = (sector as usize).checked_mul(SECTOR).ok_or(Error::Disk)?;
        let end = start.checked_add(SECTOR).ok_or(Error::Disk)?;
        out.copy_from_slice(self.get(start..end).ok_or(Error::Disk)?);
        Ok(())
    }
}

/// A file or folder found on the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    name: [u8; MAX_NAME],
    name_len: u8,
    pub folder: bool,
    /// The first cluster. 0 for an empty file.
    pub cluster: u32,
    /// In bytes. 0 for folders.
    pub size: u32,
}

impl Entry {
    pub fn name(&self) -> &[u8] {
        &self.name[..usize::from(self.name_len)]
    }

    /// A folder or file known only by where it starts, such as one named
    /// in a ticket. Its name is not kept.
    pub fn known(folder: bool, cluster: u32, size: u32) -> Self {
        Self {
            name: [0; MAX_NAME],
            name_len: 0,
            folder,
            cluster,
            size: if folder { 0 } else { size },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume {
    fat_start: u32,
    data_start: u32,
    sectors_per_cluster: u32,
    /// How many data clusters there are. They are numbered from 2.
    clusters: u32,
    root: u32,
}

fn u16_at(b: &[u8; SECTOR], at: usize) -> u32 {
    u32::from(u16::from_le_bytes([b[at], b[at + 1]]))
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

impl Volume {
    /// Checks the disk's header. `disk_sectors` is how big the disk really
    /// is: the header may not claim more.
    pub fn open(disk: &mut impl Disk, disk_sectors: u32) -> Result<Self, Error> {
        let mut b = [0; SECTOR];
        disk.read(0, &mut b)?;
        let bad = Error::NotFat32;
        if b[510] != 0x55 || b[511] != 0xAA || u16_at(&b, 11) != SECTOR as u32 {
            return Err(bad);
        }
        let sectors_per_cluster = u32::from(b[13]);
        let reserved = u16_at(&b, 14);
        let fats = u32::from(b[16]);
        // FAT32 has no fixed root folder and no 16-bit sizes.
        if !matches!(sectors_per_cluster, 1 | 2 | 4 | 8)
            || reserved == 0
            || !matches!(fats, 1 | 2)
            || u16_at(&b, 17) != 0
            || u16_at(&b, 19) != 0
            || u16_at(&b, 22) != 0
        {
            return Err(bad);
        }
        let total = u32_at(&b, 32);
        let fat_sectors = u32_at(&b, 36);
        let root = u32_at(&b, 44);
        if total > disk_sectors || fat_sectors == 0 {
            return Err(bad);
        }
        let data_start = fat_sectors
            .checked_mul(fats)
            .and_then(|f| f.checked_add(reserved))
            .ok_or(bad)?;
        let clusters = total.checked_sub(data_start).ok_or(bad)? / sectors_per_cluster;
        // The FAT must have a place for every cluster, plus the two unused.
        let fat_room = fat_sectors.checked_mul(FAT_ENTRIES_PER_SECTOR).ok_or(bad)?;
        if clusters == 0 || clusters > fat_room.saturating_sub(2) || clusters >= END_OF_CHAIN {
            return Err(bad);
        }
        let volume = Self {
            fat_start: reserved,
            data_start,
            sectors_per_cluster,
            clusters,
            root,
        };
        if !volume.is_cluster(root) {
            return Err(bad);
        }
        Ok(volume)
    }

    pub fn root(&self) -> Entry {
        Entry::known(true, self.root, 0)
    }

    fn is_cluster(&self, c: u32) -> bool {
        c >= 2 && c - 2 < self.clusters
    }

    fn cluster_bytes(&self) -> u32 {
        self.sectors_per_cluster * SECTOR as u32
    }

    fn first_sector(&self, cluster: u32) -> u32 {
        // In range: checked in `open` that every cluster fits on the disk.
        self.data_start + (cluster - 2) * self.sectors_per_cluster
    }

    /// The cluster after `c`, or `None` at the end of the chain.
    fn next(&self, disk: &mut impl Disk, c: u32) -> Result<Option<u32>, Error> {
        let mut b = [0; SECTOR];
        disk.read(self.fat_start + c / FAT_ENTRIES_PER_SECTOR, &mut b)?;
        let at = (c % FAT_ENTRIES_PER_SECTOR) as usize * 4;
        let next = u32_at(&b, at) & 0x0FFF_FFFF;
        if next >= END_OF_CHAIN {
            Ok(None)
        } else if self.is_cluster(next) {
            Ok(Some(next))
        } else {
            Err(Error::Corrupt)
        }
    }

    /// Calls `each` with every sector of a chain, in order, until it
    /// returns `false`. A chain can never be longer than the disk, so a
    /// chain that loops is caught.
    fn walk(
        &self,
        disk: &mut impl Disk,
        start: u32,
        skip: u32,
        mut each: impl FnMut(&[u8; SECTOR]) -> Result<bool, Error>,
    ) -> Result<(), Error> {
        if !self.is_cluster(start) {
            return Err(Error::Corrupt);
        }
        let mut cluster = Some(start);
        let mut b = [0; SECTOR];
        for step in 0..self.clusters {
            let Some(c) = cluster else {
                return Ok(());
            };
            if step >= skip {
                for s in 0..self.sectors_per_cluster {
                    disk.read(self.first_sector(c) + s, &mut b)?;
                    if !each(&b)? {
                        return Ok(());
                    }
                }
            }
            cluster = self.next(disk, c)?;
        }
        match cluster {
            None => Ok(()),
            Some(_) => Err(Error::Corrupt),
        }
    }

    /// The `index`th entry in a folder, counting only real ones.
    pub fn entry_at(
        &self,
        disk: &mut impl Disk,
        folder: &Entry,
        index: u32,
    ) -> Result<Option<Entry>, Error> {
        let mut seen = 0;
        let mut found = None;
        self.each_entry(disk, folder, |e| {
            if seen == index {
                found = Some(e);
                return false;
            }
            seen += 1;
            true
        })?;
        Ok(found)
    }

    fn each_entry(
        &self,
        disk: &mut impl Disk,
        folder: &Entry,
        mut each: impl FnMut(Entry) -> bool,
    ) -> Result<(), Error> {
        if !folder.folder {
            return Err(Error::NotAFolder);
        }
        self.walk(disk, folder.cluster, 0, |b| {
            for raw in b.as_chunks::<ENTRY>().0 {
                match raw[0] {
                    0 => return Ok(false),
                    0xE5 | b'.' => continue,
                    _ => {}
                }
                let attr = raw[11];
                if attr == ATTR_LONG_NAME || attr & ATTR_VOLUME != 0 {
                    continue;
                }
                let Some(entry) = parse_entry(raw, attr) else {
                    continue;
                };
                if !each(entry) {
                    return Ok(false);
                }
            }
            Ok(true)
        })
    }

    /// Follows `path` from `folder`. Never goes up: `..` is refused (D88).
    pub fn find(&self, disk: &mut impl Disk, folder: &Entry, path: &[u8]) -> Result<Entry, Error> {
        if path.is_empty() || path.len() > MAX_PATH {
            return Err(Error::BadPath);
        }
        for part in path.split(|&c| c == b'/') {
            if part.is_empty() || part == b"." || part == b".." || part.len() > MAX_NAME {
                return Err(Error::BadPath);
            }
        }
        let mut here = *folder;
        for part in path.split(|&c| c == b'/') {
            if !here.folder {
                return Err(Error::NotAFolder);
            }
            let mut found = None;
            self.each_entry(disk, &here, |e| {
                if e.name().eq_ignore_ascii_case(part) {
                    found = Some(e);
                    return false;
                }
                true
            })?;
            here = found.ok_or(Error::NotFound)?;
        }
        Ok(here)
    }

    /// Copies from `offset` in `file` into `out`, and says how many bytes.
    pub fn read(
        &self,
        disk: &mut impl Disk,
        file: &Entry,
        offset: u32,
        out: &mut [u8],
    ) -> Result<usize, Error> {
        if file.folder {
            return Err(Error::NotAFile);
        }
        let left = file.size.saturating_sub(offset) as usize;
        let want = out.len().min(left);
        if want == 0 {
            return Ok(0);
        }
        let per = self.cluster_bytes();
        let mut skip_bytes = (offset % per) as usize;
        let mut done = 0;
        self.walk(disk, file.cluster, offset / per, |b| {
            let from = skip_bytes.min(SECTOR);
            skip_bytes -= from;
            let n = (SECTOR - from).min(want - done);
            out[done..done + n].copy_from_slice(&b[from..from + n]);
            done += n;
            Ok(done < want)
        })?;
        // The chain ended before the size said it would.
        if done < want {
            return Err(Error::Corrupt);
        }
        Ok(done)
    }
}

fn parse_entry(raw: &[u8], attr: u8) -> Option<Entry> {
    let mut name = [0; MAX_NAME];
    let mut len = 0;
    let base = trim(&raw[0..8]);
    let ext = trim(&raw[8..11]);
    for &c in base {
        name[len] = c;
        len += 1;
    }
    if !ext.is_empty() {
        name[len] = b'.';
        len += 1;
        for &c in ext {
            name[len] = c;
            len += 1;
        }
    }
    // Only plain printable names; anything else is skipped, not trusted.
    if len == 0
        || !name[..len]
            .iter()
            .all(|c| c.is_ascii_graphic() && *c != b'/')
    {
        return None;
    }
    let high = u32::from(u16::from_le_bytes([raw[20], raw[21]]));
    let low = u32::from(u16::from_le_bytes([raw[26], raw[27]]));
    let cluster = (high << 16) | low;
    let folder = attr & ATTR_FOLDER != 0;
    let size = u32_at(raw, 28);
    // An empty file is the only thing allowed to have no cluster.
    if cluster == 0 && (folder || size != 0) {
        return None;
    }
    Some(Entry {
        name,
        name_len: len as u8,
        folder,
        cluster,
        size: if folder { 0 } else { size },
    })
}

fn trim(field: &[u8]) -> &[u8] {
    let end = field.iter().rposition(|&c| c != b' ').map_or(0, |i| i + 1);
    &field[..end]
}
