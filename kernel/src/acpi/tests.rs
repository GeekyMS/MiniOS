use super::*;

const BASE: u64 = 0x7f_e000;

/// A table with `signature` and `body`, its length and checksum filled in.
fn make_table(signature: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut t = vec![0; HEADER];
    t[0..4].copy_from_slice(signature);
    t.extend_from_slice(body);
    let length = t.len() as u32;
    t[4..8].copy_from_slice(&length.to_le_bytes());
    fix_checksum(&mut t, 9);
    t
}

fn fix_checksum(t: &mut [u8], at: usize) {
    t[at] = 0;
    let sum = t.iter().fold(0_u8, |s, &b| s.wrapping_add(b));
    t[at] = sum.wrapping_neg();
}

fn scope(kind: u8, id: u8, bus: u8, path: &[(u8, u8)]) -> Vec<u8> {
    let mut s = vec![kind, (6 + 2 * path.len()) as u8, 0, 0, id, bus];
    for &(d, f) in path {
        s.extend_from_slice(&[d, f]);
    }
    s
}

fn unit(all: bool, base: u64, scopes: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = scopes.concat();
    let mut u = vec![0, 0, 0, 0, u8::from(all), 0, 0, 0];
    u.extend_from_slice(&base.to_le_bytes());
    u.extend_from_slice(&body);
    let length = u.len() as u16;
    u[2..4].copy_from_slice(&length.to_le_bytes());
    u
}

/// A DMAR body: width, flags, reserved, then the structures.
fn dmar_body(flags: u8, structures: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![38, flags, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    b.extend_from_slice(&structures.concat());
    b
}

/// The firmware's memory: an RSDP, an XSDT listing `tables`, and the
/// tables, laid out from `BASE`. Returns the memory and the RSDP's address.
fn firmware(tables: &[Vec<u8>]) -> (Vec<u8>, u64) {
    let mut memory = vec![0; 64];
    let mut addresses = Vec::new();
    let xsdt_at = 64 + tables.iter().map(Vec::len).sum::<usize>();
    let mut at = 64;
    for t in tables {
        addresses.extend_from_slice(&(BASE + at as u64).to_le_bytes());
        memory.extend_from_slice(t);
        at += t.len();
    }
    memory.extend_from_slice(&make_table(b"XSDT", &addresses));
    let mut rsdp = [0; 36];
    rsdp[0..8].copy_from_slice(b"RSD PTR ");
    rsdp[15] = 2;
    rsdp[20..24].copy_from_slice(&36_u32.to_le_bytes());
    rsdp[24..32].copy_from_slice(&(BASE + xsdt_at as u64).to_le_bytes());
    fix_checksum(&mut rsdp[..20], 8);
    fix_checksum(&mut rsdp, 32);
    memory[..36].copy_from_slice(&rsdp);
    (memory, BASE)
}

/// What QEMU's PC with its Intel IOMMU gives: one unit watching every
/// device, which also filters the I/O APIC's interrupts.
fn qemu_dmar() -> Vec<u8> {
    make_table(
        b"DMAR",
        &dmar_body(
            1,
            &[unit(true, 0xfed9_0000, &[scope(3, 0, 0xff, &[(0, 0)])])],
        ),
    )
}

fn found(memory: &[u8], rsdp: u64) -> Result<Option<Dmar>, &'static str> {
    let pieces = [(BASE, memory)];
    let m = Memory { pieces: &pieces };
    find_dmar(&m, rsdp)?.map(parse_dmar).transpose()
}

/// No bridges: nothing behind any device.
fn no_bridges(_: Bdf) -> (u8, u8) {
    (0, 0)
}

#[test]
fn the_iommu_table_is_found_and_read() {
    let other = make_table(b"APIC", &[1, 2, 3, 4]);
    let (memory, rsdp) = firmware(&[other, qemu_dmar()]);
    let dmar = found(&memory, rsdp).unwrap().unwrap();
    assert_eq!(dmar.address_width, 39);
    assert_eq!(dmar.unit_count, 1);
    let u = dmar.units[0];
    assert_eq!(
        (u.base, u.all, u.segment, u.scope_count),
        (0xfed9_0000, true, 0, 1)
    );
    // Every PCI device is watched by that unit.
    let disk = bdf(0, 0x1f, 2);
    assert_eq!(
        dmar.unit_for(disk, &no_bridges).map(|u| u.base),
        Some(0xfed9_0000)
    );
    // The I/O APIC's interrupts carry the ID the table gives it.
    let (unit, source) = dmar.io_apic(0, &no_bridges).unwrap();
    assert_eq!((unit.base, source), (0xfed9_0000, bdf(0xff, 0, 0)));
    assert!(dmar.io_apic(1, &no_bridges).is_none());
    assert!(!dmar.firmware_protected_startup());
    // No IOMMU table: no IOMMU.
    let (memory, rsdp) = firmware(&[make_table(b"APIC", &[])]);
    assert_eq!(found(&memory, rsdp), Ok(None));
}

#[test]
fn which_unit_watches_a_device() {
    // Unit A lists one device and one bridge; unit B watches the rest.
    let a = unit(
        false,
        0x1000,
        &[
            scope(1, 0, 0, &[(2, 0)]),
            scope(2, 0, 0, &[(3, 0)]),
            scope(1, 0, 0, &[(3, 0), (5, 1)]),
        ],
    );
    let b = unit(true, 0x2000, &[]);
    let table = make_table(b"DMAR", &dmar_body(4, &[a, b]));
    let dmar = parse_dmar(&table).unwrap();
    assert!(dmar.firmware_protected_startup());
    // The bridge at 0:3.0 leads to buses 4 to 6.
    let behind = |d: Bdf| if d == bdf(0, 3, 0) { (4, 6) } else { (0, 0) };
    let base = |d| dmar.unit_for(d, &behind).map(|u| u.base);
    assert_eq!(base(bdf(0, 2, 0)), Some(0x1000));
    assert_eq!(base(bdf(0, 3, 0)), Some(0x1000));
    assert_eq!(base(bdf(5, 0, 0)), Some(0x1000));
    assert_eq!(base(bdf(6, 31, 7)), Some(0x1000));
    // A path through the bridge names a device behind it.
    assert_eq!(base(bdf(4, 5, 1)), Some(0x1000));
    assert_eq!(base(bdf(0, 2, 1)), Some(0x2000));
    assert_eq!(base(bdf(7, 0, 0)), Some(0x2000));

    // Without a unit for the rest, a device no unit lists is unwatched,
    // and MiniOS will not turn the disk on (D131).
    let a = unit(false, 0x1000, &[scope(1, 0, 0, &[(2, 0)])]);
    let table = make_table(b"DMAR", &dmar_body(0, &[a]));
    let dmar = parse_dmar(&table).unwrap();
    assert!(dmar.unit_for(bdf(0, 2, 0), &no_bridges).is_some());
    assert!(dmar.unit_for(bdf(0, 0x1f, 2), &no_bridges).is_none());
    // A bridge with no buses behind it set up covers only itself.
    let a = unit(false, 0x1000, &[scope(2, 0, 0, &[(3, 0)])]);
    let table = make_table(b"DMAR", &dmar_body(0, &[a]));
    let dmar = parse_dmar(&table).unwrap();
    assert!(dmar.unit_for(bdf(0, 5, 0), &no_bridges).is_none());
}

#[test]
fn damaged_firmware_tables_are_refused() {
    let (good, rsdp) = firmware(&[qemu_dmar()]);
    let xsdt_at = 64 + qemu_dmar().len();
    type Change = Box<dyn Fn(&mut Vec<u8>)>;
    let cases: Vec<(&str, Change, &str)> = vec![
        (
            "pointer signature",
            Box::new(|m| m[0] = b'X'),
            "damaged pointer",
        ),
        (
            "pointer checksum",
            Box::new(|m| m[9] ^= 1),
            "damaged pointer",
        ),
        (
            "ACPI 1.0",
            Box::new(|m| {
                m[15] = 0;
                fix_checksum(&mut m[..20], 8);
            }),
            "older than ACPI 2.0",
        ),
        (
            "pointer's whole checksum",
            Box::new(|m| m[33] ^= 1),
            "damaged pointer",
        ),
        (
            "pointer's length",
            Box::new(|m| {
                m[20] = 20;
                fix_checksum(&mut m[..36], 32);
            }),
            "damaged pointer",
        ),
        (
            "list outside the memory",
            Box::new(|m| {
                m[24..32].copy_from_slice(&0x1000_u64.to_le_bytes());
                fix_checksum(&mut m[..20], 8);
                fix_checksum(&mut m[..36], 32);
            }),
            "outside the memory",
        ),
        (
            "list signature",
            Box::new(move |m| {
                m[xsdt_at] = b'R';
                fix_checksum(&mut m[xsdt_at..], 9);
            }),
            "wrong signature",
        ),
        (
            "list checksum",
            Box::new(move |m| m[xsdt_at + 9] ^= 1),
            "checksum",
        ),
        (
            "list runs past the memory",
            Box::new(move |m| {
                m[xsdt_at + 5] = 1;
                fix_checksum(&mut m[xsdt_at..], 9);
            }),
            "runs outside",
        ),
        (
            "list shorter than its header",
            Box::new(move |m| {
                m[xsdt_at + 4] = 10;
                fix_checksum(&mut m[xsdt_at..], 9);
            }),
            "shorter than its header",
        ),
        (
            "list of part entries",
            Box::new(move |m| {
                let length = le32(m, xsdt_at + 4) + 4;
                m.extend_from_slice(&[0; 4]);
                m[xsdt_at + 4..xsdt_at + 8].copy_from_slice(&length.to_le_bytes());
                fix_checksum(&mut m[xsdt_at..], 9);
            }),
            "list of tables is damaged",
        ),
        (
            "IOMMU table checksum",
            Box::new(|m| m[64 + 40] ^= 1),
            "checksum",
        ),
        (
            "IOMMU table past the memory",
            Box::new(|m| {
                m[64 + 6] = 1;
                fix_checksum(&mut m[64..64 + 48 + 24], 9);
            }),
            "runs outside",
        ),
    ];
    for (what, change, why) in cases {
        let mut m = good.clone();
        change(&mut m);
        let error = found(&m, rsdp).unwrap_err();
        assert!(error.contains(why), "{what}: {error}");
    }
    assert!(found(&good, 0).unwrap_err().contains("no hardware tables"));
    assert!(found(&good, BASE - 8).unwrap_err().contains("outside"));
    let (two, rsdp) = firmware(&[qemu_dmar(), qemu_dmar()]);
    assert!(found(&two, rsdp).unwrap_err().contains("two IOMMU tables"));
}

#[test]
fn damaged_iommu_tables_are_refused() {
    let good_unit = || unit(true, 0x1000, &[scope(3, 0, 0, &[(0, 0)])]);
    let read = |structures: &[Vec<u8>]| parse_dmar(&make_table(b"DMAR", &dmar_body(0, structures)));
    assert!(read(&[good_unit()]).is_ok());
    let mut zero_length = good_unit();
    zero_length[2..4].fill(0);
    let mut too_long = good_unit();
    too_long[2] = 200;
    let mut short_unit = vec![0, 0, 12, 0];
    short_unit.extend_from_slice(&[0; 8]);
    let bad_scope = |s: Vec<u8>| unit(true, 0x1000, &[s]);
    let mut odd = scope(1, 0, 0, &[(1, 0)]);
    odd[1] = 9;
    odd.push(0);
    let mut over = scope(1, 0, 0, &[(1, 0)]);
    over[1] = 12;
    let cases: Vec<(&str, Vec<Vec<u8>>, &str)> = vec![
        ("zero length", vec![zero_length], "damaged"),
        ("runs past the end", vec![too_long], "damaged"),
        ("a part structure header", vec![vec![0, 0]], "damaged"),
        ("unit too short", vec![short_unit], "damaged"),
        (
            "registers not on a page",
            vec![unit(true, 0x1004, &[])],
            "registers",
        ),
        ("registers at 0", vec![unit(true, 0, &[])], "registers"),
        (
            "scope too short",
            vec![bad_scope(vec![1, 6, 0, 0, 0, 0])],
            "damaged",
        ),
        ("scope odd length", vec![bad_scope(odd)], "damaged"),
        ("scope past its unit", vec![bad_scope(over)], "damaged"),
        (
            "path too deep",
            vec![bad_scope(scope(1, 0, 0, &[(1, 0); MAX_PATH + 1]))],
            "too deep",
        ),
        (
            "too many scopes",
            vec![unit(
                true,
                0x1000,
                &vec![scope(1, 0, 0, &[(1, 0)]); MAX_SCOPES + 1],
            )],
            "too many devices",
        ),
        (
            "too many units",
            (0..=MAX_UNITS as u64)
                .map(|i| unit(false, 0x1000 * (i + 1), &[]))
                .collect(),
            "too many units",
        ),
        (
            "two units, one set of registers",
            vec![unit(false, 0x1000, &[]), unit(true, 0x1000, &[])],
            "share",
        ),
        ("no unit", vec![], "no IOMMU"),
        (
            "only other structures",
            vec![vec![1, 0, 8, 0, 0, 0, 0, 0]],
            "no IOMMU",
        ),
    ];
    for (what, structures, why) in cases {
        let error = read(&structures).unwrap_err();
        assert!(error.contains(why), "{what}: {error}");
    }
    assert!(parse_dmar(&[0; 40]).is_err());
}

/// Random damage anywhere: never a panic, never a read outside the
/// memory, and a unit found is one the table really lists.
#[test]
fn randomly_damaged_firmware_tables_never_crash_the_reader() {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let (good, rsdp) = firmware(&[make_table(b"APIC", &[0; 20]), qemu_dmar()]);
    for _ in 0..20_000 {
        let mut m = good.clone();
        for _ in 0..1 + next() % 3 {
            let at = (next() % m.len() as u64) as usize;
            m[at] = next() as u8;
        }
        if let Ok(Some(dmar)) = found(&m, rsdp) {
            assert!((1..=MAX_UNITS).contains(&dmar.unit_count));
            for u in dmar.units() {
                assert!(u.base != 0 && u.base % 4096 == 0);
                assert!(u.scope_count <= MAX_SCOPES);
                let (first, last) = (next() as u8, next() as u8);
                let _ = dmar.unit_for(bdf(0, 0x1f, 2), &|_| (first, last));
            }
        }
    }
}
