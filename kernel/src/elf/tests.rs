use super::*;

/// A part: where it goes, its rules, what the file holds, how big it is.
#[derive(Clone, Copy)]
struct P {
    at: u64,
    flags: u32,
    file: u64,
    memory: u64,
}

const R: u32 = 4;
const RX: u32 = 4 | RUN;
const RW: u32 = 4 | WRITE;

/// Fix-up and dynamic tables live in the first part, at these places.
const DYN_AT: usize = 0x200;
const RELA_AT: usize = 0x300;

struct Elf {
    parts: Vec<P>,
    extra_headers: Vec<(u32, u32)>,
    entry: u64,
    fixups: Vec<(u64, u64, u64)>,
    dynamic: Vec<(u64, u64)>,
}

fn good() -> Elf {
    Elf {
        parts: vec![
            P {
                at: 0,
                flags: R,
                file: 0x400,
                memory: 0x400,
            },
            P {
                at: 0x1000,
                flags: RX,
                file: 0x100,
                memory: 0x100,
            },
            P {
                at: 0x2000,
                flags: RW,
                file: 0x20,
                memory: 0x3000,
            },
        ],
        extra_headers: vec![(GNU_STACK, RW)],
        entry: 0x1000,
        fixups: vec![
            (0x2000, R_AARCH64_RELATIVE, 0x1010),
            (0x2008, R_AARCH64_RELATIVE, 0),
        ],
        dynamic: vec![],
    }
}

impl Elf {
    fn bytes(&self) -> Vec<u8> {
        let end = self
            .parts
            .iter()
            .map(|p| p.at + p.file)
            .max()
            .unwrap_or(0x400);
        let mut b: Vec<u8> = (0..end.max(0x400) as usize)
            .map(|i| (i % 251) as u8)
            .collect();
        b[..64].fill(0);
        b[..4].copy_from_slice(b"\x7fELF");
        b[4..8].copy_from_slice(&[2, 1, 1, 0]);
        b[16..18].copy_from_slice(&3u16.to_le_bytes());
        b[18..20].copy_from_slice(&183u16.to_le_bytes());
        b[20..24].copy_from_slice(&1u32.to_le_bytes());
        b[24..32].copy_from_slice(&self.entry.to_le_bytes());
        b[32..40].copy_from_slice(&64u64.to_le_bytes());
        b[54..56].copy_from_slice(&56u16.to_le_bytes());
        let mut headers: Vec<[u8; 56]> = Vec::new();
        let mut header = |kind: u32, flags: u32, offset: u64, at: u64, file: u64, memory: u64| {
            let mut h = [0; 56];
            h[0..4].copy_from_slice(&kind.to_le_bytes());
            h[4..8].copy_from_slice(&flags.to_le_bytes());
            h[8..16].copy_from_slice(&offset.to_le_bytes());
            h[16..24].copy_from_slice(&at.to_le_bytes());
            h[32..40].copy_from_slice(&file.to_le_bytes());
            h[40..48].copy_from_slice(&memory.to_le_bytes());
            headers.push(h);
        };
        for p in &self.parts {
            header(LOAD, p.flags, p.at, p.at, p.file, p.memory);
        }
        for &(kind, flags) in &self.extra_headers {
            header(kind, flags, 0, 0, 0, 0);
        }
        let mut dynamic = vec![
            (DT_RELA, RELA_AT as u64),
            (DT_RELASZ, 24 * self.fixups.len() as u64),
            (DT_RELAENT, 24),
        ];
        dynamic.extend(&self.dynamic);
        dynamic.push((DT_NULL, 0));
        header(
            DYNAMIC,
            RW,
            DYN_AT as u64,
            DYN_AT as u64,
            16 * dynamic.len() as u64,
            0,
        );
        b[56..58].copy_from_slice(&(headers.len() as u16).to_le_bytes());
        for (i, h) in headers.iter().enumerate() {
            b[64 + i * 56..64 + (i + 1) * 56].copy_from_slice(h);
        }
        for (i, (tag, value)) in dynamic.iter().enumerate() {
            let at = DYN_AT + i * 16;
            b[at..at + 8].copy_from_slice(&tag.to_le_bytes());
            b[at + 8..at + 16].copy_from_slice(&value.to_le_bytes());
        }
        for (i, (place, kind, addend)) in self.fixups.iter().enumerate() {
            let at = RELA_AT + i * 24;
            b[at..at + 8].copy_from_slice(&place.to_le_bytes());
            b[at + 8..at + 16].copy_from_slice(&kind.to_le_bytes());
            b[at + 16..at + 24].copy_from_slice(&addend.to_le_bytes());
        }
        b
    }

    fn check(&self) -> Result<(), ElfError> {
        Image::check(&self.bytes()).map(|_| ())
    }
}

#[test]
fn a_good_program_is_laid_out_and_fixed_up() {
    let bytes = good().bytes();
    let image = Image::check(&bytes).unwrap();
    assert_eq!(image.pages, 5);
    assert_eq!(image.entry, 0x1000);
    let access: Vec<ProgramAccess> = (0..5).map(|p| image.access(p)).collect();
    use ProgramAccess::*;
    assert_eq!(access, [ReadOnly, Code, Data, Data, Data]);

    let base = 0x4000_0000;
    let mut page = [0xAA; PAGE];
    image.fill(0, base, &mut page);
    assert_eq!(&page[..0x400], &bytes[..0x400]);
    let mut page = [0; PAGE];
    image.fill(2, base, &mut page);
    assert_eq!(page[0..8], (base as u64 + 0x1010).to_le_bytes());
    assert_eq!(page[8..16], (base as u64).to_le_bytes());
    assert_eq!(page[16..0x20], bytes[0x2010..0x2020]);
    assert!(page[0x20..].iter().all(|&b| b == 0), "the rest is zero");
}

fn refused(change: impl FnOnce(&mut Elf), why: ElfError) {
    let mut elf = good();
    change(&mut elf);
    assert_eq!(elf.check(), Err(why));
}

fn patched(at: usize, bytes: &[u8]) -> Result<(), ElfError> {
    let mut b = good().bytes();
    b[at..at + bytes.len()].copy_from_slice(bytes);
    Image::check(&b).map(|_| ())
}

#[test]
fn other_kinds_of_file_are_refused() {
    assert_eq!(Image::check(b"").map(|_| ()), Err(ElfError::OutOfBounds));
    assert_eq!(patched(0, b"MZ"), Err(ElfError::Kind));
    assert_eq!(patched(4, &[1]), Err(ElfError::Kind), "32-bit");
    assert_eq!(patched(5, &[2]), Err(ElfError::Kind), "big-endian");
    assert_eq!(
        patched(16, &2u16.to_le_bytes()),
        Err(ElfError::Kind),
        "fixed address"
    );
    assert_eq!(
        patched(18, &62u16.to_le_bytes()),
        Err(ElfError::Kind),
        "x86-64"
    );
    assert_eq!(patched(54, &64u16.to_le_bytes()), Err(ElfError::Kind));
    assert_eq!(
        patched(56, &17u16.to_le_bytes()),
        Err(ElfError::Unsupported)
    );
    assert_eq!(
        patched(32, &u64::MAX.to_le_bytes()),
        Err(ElfError::OutOfBounds)
    );
    assert_eq!(
        patched(32, &0x2000u64.to_le_bytes()),
        Err(ElfError::OutOfBounds)
    );
}

#[test]
fn writable_code_is_refused() {
    refused(
        |e| e.parts[1].flags = 4 | RUN | WRITE,
        ElfError::WritableCode,
    );
    refused(
        |e| e.extra_headers = vec![(GNU_STACK, RW | RUN)],
        ElfError::WritableCode,
    );
}

#[test]
fn parts_must_follow_each_other_on_pages() {
    refused(|e| e.parts[1].at = 0x2000, ElfError::Shape);
    refused(|e| e.parts[2].at = 0x1000, ElfError::Shape);
    refused(|e| e.parts[1].at = 0x1008, ElfError::Shape);
    refused(|e| e.parts[2].file = 0x4000, ElfError::Shape);
    refused(|e| e.parts[2].memory = 0, ElfError::Shape);
    refused(|e| e.parts.clear(), ElfError::Shape);
    refused(|e| e.parts[0].at = 0x1000, ElfError::Shape);
    refused(|e| e.parts[2].memory = MAX_SPAN as u64, ElfError::TooBig);
    refused(|e| e.parts[2].memory = u64::MAX, ElfError::TooBig);
    refused(
        |e| {
            e.parts.push(P {
                at: 0x6000,
                flags: R,
                file: 0,
                memory: 1,
            })
        },
        ElfError::Shape,
    );
    let more: Vec<P> = (0..2)
        .map(|i| P {
            at: 0x5000 + i * 0x1000,
            flags: R,
            file: 0,
            memory: 1,
        })
        .collect();
    refused(|e| e.parts.extend(more), ElfError::Unsupported);
}

#[test]
fn the_file_must_hold_what_it_claims() {
    let mut b = good().bytes();
    b.truncate(0x2010);
    assert_eq!(Image::check(&b).map(|_| ()), Err(ElfError::OutOfBounds));
}

#[test]
fn needing_more_than_the_kernel_offers_is_refused() {
    refused(|e| e.extra_headers.push((3, R)), ElfError::Unsupported);
    refused(|e| e.extra_headers.push((7, R)), ElfError::Unsupported);
    refused(|e| e.dynamic.push((DT_NEEDED, 1)), ElfError::Unsupported);
    refused(|e| e.dynamic.push((DT_JMPREL, 1)), ElfError::Unsupported);
    refused(|e| e.dynamic.push((DT_TEXTREL, 0)), ElfError::Unsupported);
    refused(
        |e| e.dynamic.push((DT_FLAGS, DF_TEXTREL)),
        ElfError::Unsupported,
    );
    refused(|e| e.dynamic.push((DT_RELAENT, 16)), ElfError::Unsupported);
}

#[test]
fn the_start_must_be_code() {
    refused(|e| e.entry = 0x2000, ElfError::OutOfBounds);
    refused(|e| e.entry = 0, ElfError::OutOfBounds);
    refused(|e| e.entry = 0x1002, ElfError::OutOfBounds);
    refused(|e| e.entry = u64::MAX, ElfError::OutOfBounds);
}

#[test]
fn fixups_only_write_data_with_places_inside_the_program() {
    let fix = |f: (u64, u64, u64)| move |e: &mut Elf| e.fixups.push(f);
    refused(fix((0x1000, R_AARCH64_RELATIVE, 0)), ElfError::OutOfBounds);
    refused(fix((0x0, R_AARCH64_RELATIVE, 0)), ElfError::OutOfBounds);
    refused(fix((0x2004, R_AARCH64_RELATIVE, 0)), ElfError::OutOfBounds);
    refused(fix((0x9000, R_AARCH64_RELATIVE, 0)), ElfError::OutOfBounds);
    refused(
        fix((0x2010, R_AARCH64_RELATIVE, 0x5001)),
        ElfError::OutOfBounds,
    );
    refused(fix((0x2010, 257, 0)), ElfError::Unsupported);
    refused(
        fix((0x2010, R_AARCH64_RELATIVE | 1 << 32, 0)),
        ElfError::Unsupported,
    );
    // The table itself must be inside the file.
    refused(|e| e.dynamic.push((DT_RELA, 0x3000)), ElfError::OutOfBounds);
    refused(|e| e.dynamic.push((DT_RELASZ, 25)), ElfError::Unsupported);
    refused(
        |e| e.dynamic.push((DT_RELASZ, 24 << 20)),
        ElfError::Unsupported,
    );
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
}

#[test]
fn random_damage_never_gets_past_the_rules() {
    let good = good().bytes();
    let mut random = Random(0x2545_f491_4f6c_dd1d);
    let mut accepted = 0;
    for _ in 0..50_000 {
        let mut b = good.clone();
        for _ in 0..1 + random.next() % 6 {
            // Mostly the headers and the tables.
            let at = (random.next() % 0x360) as usize;
            b[at] = random.next() as u8;
        }
        let Ok(image) = Image::check(&b) else {
            continue;
        };
        accepted += 1;
        assert!(image.pages > 0 && image.pages * PAGE <= MAX_SPAN);
        assert_eq!(image.access(image.entry / PAGE), ProgramAccess::Code);
        for (_, place, _) in image.fixups() {
            assert_eq!(image.access(place as usize / PAGE), ProgramAccess::Data);
        }
        let mut page = [0; PAGE];
        for p in 0..image.pages {
            image.fill(p, 0x4000_0000, &mut page);
        }
    }
    assert!(accepted > 1000, "{accepted}");
}

/// The real programs, as built for the Pi by the kernel's build script.
fn built(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("OUT_DIR")).join(name);
    std::fs::read(path).unwrap()
}

#[test]
fn the_real_programs_pass_and_the_broken_copy_does_not() {
    for name in [
        "fs",
        "librarian",
        "reader",
        "fs_attacks",
        "bad_server",
        "stranded",
    ] {
        let bytes = built(name);
        let image = Image::check(&bytes).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(
            image.access(image.entry / PAGE),
            ProgramAccess::Code,
            "{name}"
        );
        assert!(image.pages < 32, "{name} is {} pages", image.pages);
    }
    let broken = built("writable_code");
    assert_eq!(
        Image::check(&broken).map(|_| ()),
        Err(ElfError::WritableCode)
    );
}
