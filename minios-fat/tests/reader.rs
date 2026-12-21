//! The FAT32 reader, on good disks and hostile ones.
use minios_fat::{Entry, Error, SECTOR, Volume, make};

const SECTORS: u32 = 2048;
/// Where things are in an image of `SECTORS` sectors (see `make`).
const FAT: usize = 32 * SECTOR;
const DATA: usize = (32 + SECTORS as usize / 128 + 1) * SECTOR;

fn long_text() -> Vec<u8> {
    (0..3000u32).map(|i| b'a' + (i % 26) as u8).collect()
}

fn sample() -> Vec<u8> {
    let long = long_text();
    make::image(
        SECTORS,
        &[
            ("HELLO.TXT", b"hello"),
            ("EMPTY.TXT", b""),
            ("DOCS/NOTE.TXT", b"a note"),
            ("DOCS/LONG.TXT", &long),
            ("DOCS/DEEP/INNER.BIN", b"inner"),
            ("SECRET/KEY.TXT", b"do not read"),
        ],
    )
}

fn open(image: &[u8]) -> Result<Volume, Error> {
    let mut disk = image;
    Volume::open(&mut disk, (image.len() / SECTOR) as u32)
}

fn find(image: &[u8], from: &Entry, path: &str) -> Result<Entry, Error> {
    let mut disk = image;
    open(image)?.find(&mut disk, from, path.as_bytes())
}

fn read_all(image: &[u8], path: &str) -> Result<Vec<u8>, Error> {
    let v = open(image)?;
    let mut disk = image;
    let file = v.find(&mut disk, &v.root(), path.as_bytes())?;
    let mut out = vec![0; file.size as usize + 10];
    let n = v.read(&mut disk, &file, 0, &mut out)?;
    out.truncate(n);
    Ok(out)
}

#[test]
fn files_and_folders_are_found_and_read() {
    let img = sample();
    assert_eq!(read_all(&img, "HELLO.TXT").unwrap(), b"hello");
    assert_eq!(read_all(&img, "hello.txt").unwrap(), b"hello", "any case");
    assert_eq!(read_all(&img, "EMPTY.TXT").unwrap(), b"");
    assert_eq!(read_all(&img, "DOCS/NOTE.TXT").unwrap(), b"a note");
    assert_eq!(read_all(&img, "DOCS/DEEP/INNER.BIN").unwrap(), b"inner");
    assert_eq!(read_all(&img, "DOCS/LONG.TXT").unwrap(), long_text());
}

#[test]
fn reading_starts_anywhere_and_stops_at_the_end() {
    let img = sample();
    let v = open(&img).unwrap();
    let mut disk = &img[..];
    let file = v.find(&mut disk, &v.root(), b"DOCS/LONG.TXT").unwrap();
    let long = long_text();
    for offset in [0, 1, 511, 512, 513, 1500, 2999] {
        let mut out = [0; 700];
        let n = v.read(&mut disk, &file, offset, &mut out).unwrap();
        let expect = &long[offset as usize..(offset as usize + 700).min(3000)];
        assert_eq!(&out[..n], expect, "at {offset}");
    }
    let mut out = [0; 10];
    assert_eq!(v.read(&mut disk, &file, 3000, &mut out), Ok(0));
    assert_eq!(v.read(&mut disk, &file, u32::MAX, &mut out), Ok(0));
}

#[test]
fn a_folder_is_listed() {
    let img = sample();
    let v = open(&img).unwrap();
    let mut disk = &img[..];
    let docs = v.find(&mut disk, &v.root(), b"DOCS").unwrap();
    let mut names = Vec::new();
    for i in 0.. {
        match v.entry_at(&mut disk, &docs, i).unwrap() {
            Some(e) => names.push(String::from_utf8(e.name().to_vec()).unwrap()),
            None => break,
        }
    }
    assert_eq!(names, ["DEEP", "LONG.TXT", "NOTE.TXT"], "no . or ..");
}

#[test]
fn a_root_with_many_entries_spans_clusters() {
    let names: Vec<String> = (0..40).map(|i| format!("F{i}.TXT")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
    let img = make::image(SECTORS, &files);
    for n in &names {
        assert_eq!(read_all(&img, n).unwrap(), b"x", "{n}");
    }
}

#[test]
fn paths_cannot_climb_or_cheat() {
    let img = sample();
    let v = open(&img).unwrap();
    let mut disk = &img[..];
    let docs = v.find(&mut disk, &v.root(), b"DOCS").unwrap();
    let long = "A/".repeat(200);
    for bad in [
        "",
        "/",
        "/SECRET/KEY.TXT",
        "..",
        ".",
        "../SECRET/KEY.TXT",
        "DEEP/../../SECRET/KEY.TXT",
        "./NOTE.TXT",
        "DEEP//INNER.BIN",
        "NOTE.TXT/",
        "AVERYLONGNAME.TXT",
        long.as_str(),
    ] {
        assert_eq!(find(&img, &docs, bad), Err(Error::BadPath), "{bad:?}");
    }
    // From inside DOCS, the secret is simply not there.
    assert_eq!(find(&img, &docs, "SECRET/KEY.TXT"), Err(Error::NotFound));
    assert_eq!(find(&img, &docs, "KEY.TXT"), Err(Error::NotFound));
    assert_eq!(find(&img, &docs, "NOTE.TXT/X"), Err(Error::NotAFolder));
    let note = find(&img, &docs, "NOTE.TXT").unwrap();
    assert_eq!(find(&img, &note, "X"), Err(Error::NotAFolder));
    assert_eq!(
        v.read(&mut disk, &docs, 0, &mut [0; 4]),
        Err(Error::NotAFile)
    );
}

fn put32(img: &mut [u8], at: usize, value: u32) {
    img[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn bad_headers_are_refused() {
    let good = sample();
    let mut cases: Vec<(&str, Vec<u8>)> = Vec::new();
    let mut with = |what, change: &dyn Fn(&mut Vec<u8>)| {
        let mut img = good.clone();
        change(&mut img);
        cases.push((what, img));
    };
    with("no signature", &|i| i[510] = 0);
    with("sector size", &|i| i[12] = 4);
    with("sectors per cluster 0", &|i| i[13] = 0);
    with("sectors per cluster 128", &|i| i[13] = 128);
    with("no reserved sectors", &|i| i[14..16].fill(0));
    with("no FATs", &|i| i[16] = 0);
    with("FAT16 fields", &|i| i[22] = 1);
    with("bigger than the disk", &|i| put32(i, 32, SECTORS + 1));
    with("huge", &|i| put32(i, 32, u32::MAX));
    with("no FAT", &|i| put32(i, 36, 0));
    with("FAT past the end", &|i| put32(i, 36, u32::MAX / 2));
    with("FAT too small", &|i| put32(i, 36, 1));
    with("root 0", &|i| put32(i, 44, 0));
    with("root past the end", &|i| put32(i, 44, SECTORS * 2));
    with("too short", &|i| i.truncate(100));
    for (what, img) in cases {
        let mut disk = &img[..];
        let got = Volume::open(&mut disk, (img.len() / SECTOR).max(1) as u32);
        assert!(got.is_err(), "{what}");
    }
}

/// The first cluster of a file in the sample.
fn cluster_of(img: &[u8], path: &str) -> u32 {
    find(img, &open(img).unwrap().root(), path).unwrap().cluster
}

#[test]
fn a_chain_that_loops_is_caught() {
    let mut img = sample();
    let c = cluster_of(&img, "DOCS/LONG.TXT");
    // Its third cluster points back to its first.
    put32(&mut img, FAT + (c as usize + 2) * 4, c);
    let v = open(&img).unwrap();
    let mut disk = &img[..];
    let mut file = v.find(&mut disk, &v.root(), b"DOCS/LONG.TXT").unwrap();
    file.size = u32::MAX;
    let mut out = vec![0; 1 << 20];
    assert_eq!(v.read(&mut disk, &file, 0, &mut out), Err(Error::Corrupt));
    // And a folder whose chain loops on itself.
    let mut img = sample();
    let docs = cluster_of(&img, "DOCS");
    put32(&mut img, FAT + docs as usize * 4, docs);
    // No end-of-list marker, so the reader has to follow the chain.
    let at = DATA + (docs as usize - 2) * SECTOR;
    for e in 5..SECTOR / 32 {
        img[at + e * 32] = 0xE5;
    }
    let root = open(&img).unwrap().root();
    assert_eq!(find(&img, &root, "DOCS/NOPE"), Err(Error::Corrupt));
}

#[test]
fn chains_that_lead_off_the_disk_are_caught() {
    for bad in [0, 1, 0x0FFF_FFF7, SECTORS * 4] {
        let mut img = sample();
        let c = cluster_of(&img, "DOCS/LONG.TXT");
        put32(&mut img, FAT + c as usize * 4, bad);
        assert_eq!(
            read_all(&img, "DOCS/LONG.TXT"),
            Err(Error::Corrupt),
            "{bad:#x}"
        );
    }
}

#[test]
fn a_size_larger_than_the_chain_is_caught() {
    let mut img = sample();
    // Find HELLO.TXT's entry in the root folder and give it a huge size.
    let root = DATA;
    let at = (0..64)
        .map(|i| root + i * 32)
        .find(|&e| &img[e..e + 8] == b"HELLO   ")
        .unwrap();
    put32(&mut img, at + 28, 1 << 30);
    assert_eq!(read_all(&img, "HELLO.TXT"), Err(Error::Corrupt));
}

#[test]
fn odd_entries_are_skipped_not_trusted() {
    let mut img = sample();
    let root = DATA;
    let at = (0..64)
        .map(|i| root + i * 32)
        .find(|&e| &img[e..e + 8] == b"HELLO   ")
        .unwrap();
    // A control character in the name.
    img[at + 1] = 0x1b;
    assert_eq!(read_all(&img, "HELLO.TXT"), Err(Error::NotFound));
    // A folder with no cluster.
    let mut img = sample();
    let at = (0..64)
        .map(|i| root + i * 32)
        .find(|&e| &img[e..e + 8] == b"DOCS    ")
        .unwrap();
    img[at + 20..at + 22].fill(0);
    img[at + 26..at + 28].fill(0);
    assert_eq!(read_all(&img, "DOCS/NOTE.TXT"), Err(Error::NotFound));
}

/// A small random number maker, so the test is the same every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Visits everything reachable, the way a curious program would. Must end
/// and never panic, whatever the disk says.
fn explore(v: &Volume, disk: &mut &[u8], folder: &Entry, depth: u32) {
    if depth > 4 {
        return;
    }
    for i in 0..40 {
        let Ok(Some(e)) = v.entry_at(disk, folder, i) else {
            return;
        };
        if e.folder {
            explore(v, disk, &e, depth + 1);
        } else {
            let mut out = [0; 2048];
            let _ = v.read(disk, &e, 0, &mut out);
            let _ = v.read(disk, &e, e.size.saturating_sub(10), &mut out);
        }
        let _ = v.find(disk, folder, e.name());
    }
}

#[test]
fn random_damage_never_crashes_the_reader() {
    let good = sample();
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let hot = DATA + 64 * SECTOR;
    let mut opened = 0;
    for _ in 0..20_000 {
        let mut img = good.clone();
        for _ in 0..1 + random.below(8) {
            // Mostly the header, the FAT and the folders.
            let at = match random.below(4) {
                0 => random.below(SECTOR),
                1 => FAT + random.below(512),
                2 => DATA + random.below(hot - DATA),
                _ => random.below(img.len()),
            };
            img[at] = random.next() as u8;
        }
        let mut disk = &img[..];
        if let Ok(v) = Volume::open(&mut disk, SECTORS) {
            opened += 1;
            explore(&v, &mut disk, &v.root(), 0);
            // Tickets name places directly: any number must be safe.
            let made_up = Entry::known(
                random.below(2) == 0,
                random.next() as u32,
                random.next() as u32,
            );
            explore(&v, &mut disk, &made_up, 3);
        }
    }
    assert!(
        opened > 10_000,
        "most damage should not stop the disk opening: {opened}"
    );
}
