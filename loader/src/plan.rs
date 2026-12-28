//! Reads the kernel file and works out where each part goes. Only reads:
//! the copying is in `firmware`. The kernel is ours and built with the
//! loader, but it is checked as strictly as a program would be.
use core::ops::Range;

pub const KERNEL_BASE: u64 = 0xffff_ff80_0000_0000;
/// Where the kernel goes, and the most it may take (`pc.ld`,
/// `board::pc::IMAGE_LIMIT`).
pub const LOWEST: u64 = 1 << 20;
pub const HIGHEST: u64 = 8 << 20;
pub const PAGE: u64 = 4096;
pub const MAX_PARTS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// Its physical address.
    pub at: u64,
    /// The bytes of the file to copy there. The rest, up to `size`, is
    /// zeros.
    pub file: Range<usize>,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The physical memory the kernel needs, whole pages.
    pub memory: Range<u64>,
    pub entry: u64,
    pub parts: [Option<Part>; MAX_PARTS],
}

fn u16_at(file: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(file.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(file: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(file: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(file.get(at..at + 8)?.try_into().ok()?))
}

const LOAD: u32 = 1;
const DYNAMIC: u32 = 2;
const INTERPRETER: u32 = 3;

pub fn plan(file: &[u8]) -> Result<Plan, &'static str> {
    let bad = "the kernel file is damaged";
    if file.get(..8) != Some(&[0x7f, b'E', b'L', b'F', 2, 1, 1, 0][..]) {
        return Err("the kernel is not a 64-bit little-endian ELF file");
    }
    if u16_at(file, 16) != Some(2) || u16_at(file, 18) != Some(62) {
        return Err("the kernel is not a fixed-address x86-64 program");
    }
    let entry = u64_at(file, 24).ok_or(bad)?;
    let headers = u64_at(file, 32).ok_or(bad)? as usize;
    let header_size = u16_at(file, 54).ok_or(bad)? as usize;
    let count = u16_at(file, 56).ok_or(bad)? as usize;
    if header_size != 56 {
        return Err(bad);
    }
    let mut parts: [Option<Part>; MAX_PARTS] = Default::default();
    let mut used = 0;
    let (mut low, mut high) = (u64::MAX, 0);
    for i in 0..count {
        let h = headers
            .checked_add(i.checked_mul(56).ok_or(bad)?)
            .ok_or(bad)?;
        let kind = u32_at(file, h).ok_or(bad)?;
        if kind == DYNAMIC || kind == INTERPRETER {
            return Err("the kernel needs fixing up after loading, which it must not");
        }
        if kind != LOAD {
            continue;
        }
        let offset = u64_at(file, h + 8).ok_or(bad)?;
        let virtual_at = u64_at(file, h + 16).ok_or(bad)?;
        let at = u64_at(file, h + 24).ok_or(bad)?;
        let file_size = u64_at(file, h + 32).ok_or(bad)?;
        let size = u64_at(file, h + 40).ok_or(bad)?;
        let end = at.checked_add(size).ok_or(bad)?;
        if file_size > size || virtual_at != at.wrapping_add(KERNEL_BASE) {
            return Err(bad);
        }
        if at < LOWEST || end > HIGHEST {
            return Err("the kernel does not fit its place in memory");
        }
        let start = usize::try_from(offset).map_err(|_| bad)?;
        let stop = start
            .checked_add(usize::try_from(file_size).map_err(|_| bad)?)
            .ok_or(bad)?;
        if stop > file.len() {
            return Err(bad);
        }
        if parts
            .iter()
            .flatten()
            .any(|p| at < p.at + p.size && p.at < end)
        {
            return Err("two parts of the kernel overlap");
        }
        *parts.get_mut(used).ok_or("the kernel has too many parts")? = Some(Part {
            at,
            file: start..stop,
            size,
        });
        used += 1;
        low = low.min(at);
        high = high.max(end);
    }
    if used == 0 {
        return Err("the kernel has nothing to load");
    }
    let memory = low / PAGE * PAGE..high.div_ceil(PAGE) * PAGE;
    let runs = parts.iter().flatten().any(|p| {
        let start = p.at + KERNEL_BASE;
        (start..start + p.size).contains(&entry)
    });
    if !runs {
        return Err("the kernel starts outside itself");
    }
    Ok(Plan {
        memory,
        entry,
        parts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A kernel file with the given parts: (physical, file bytes, size).
    fn kernel(entry: u64, parts: &[(u64, usize, u64)], extra_kind: Option<u32>) -> Vec<u8> {
        let count = parts.len() + usize::from(extra_kind.is_some());
        let mut f = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0];
        f.resize(64, 0);
        f[16..18].copy_from_slice(&2u16.to_le_bytes());
        f[18..20].copy_from_slice(&62u16.to_le_bytes());
        f[24..32].copy_from_slice(&entry.to_le_bytes());
        f[32..40].copy_from_slice(&64u64.to_le_bytes());
        f[54..56].copy_from_slice(&56u16.to_le_bytes());
        f[56..58].copy_from_slice(&(count as u16).to_le_bytes());
        let mut data_at = 64 + 56 * count;
        let mut headers = Vec::new();
        for &(at, bytes, size) in parts {
            let mut h = vec![0u8; 56];
            h[0..4].copy_from_slice(&LOAD.to_le_bytes());
            h[8..16].copy_from_slice(&(data_at as u64).to_le_bytes());
            h[16..24].copy_from_slice(&(at + KERNEL_BASE).to_le_bytes());
            h[24..32].copy_from_slice(&at.to_le_bytes());
            h[32..40].copy_from_slice(&(bytes as u64).to_le_bytes());
            h[40..48].copy_from_slice(&size.to_le_bytes());
            headers.extend(h);
            data_at += bytes;
        }
        if let Some(kind) = extra_kind {
            let mut h = vec![0u8; 56];
            h[0..4].copy_from_slice(&kind.to_le_bytes());
            headers.extend(h);
        }
        f.extend(headers);
        f.resize(data_at, 0xab);
        f
    }

    #[test]
    fn a_good_kernel_is_planned() {
        let f = kernel(
            KERNEL_BASE + LOWEST,
            &[(LOWEST, 100, 4096), (LOWEST + 8192, 10, 9000)],
            None,
        );
        let plan = plan(&f).unwrap();
        assert_eq!(plan.memory, LOWEST..LOWEST + 8192 + 12288);
        assert_eq!(plan.entry, KERNEL_BASE + LOWEST);
        let first = plan.parts[0].clone().unwrap();
        assert_eq!(
            (first.at, first.file.len(), first.size),
            (LOWEST, 100, 4096)
        );
        assert!(plan.parts[2].is_none());
    }

    #[test]
    fn a_bad_kernel_is_refused() {
        let good = |entry| kernel(entry, &[(LOWEST, 100, 4096)], None);
        assert!(plan(&good(KERNEL_BASE + LOWEST)).is_ok());
        for (file, why) in [
            (b"MZ".to_vec(), "not a 64-bit"),
            (good(KERNEL_BASE + LOWEST + 4096), "starts outside"),
            (good(LOWEST), "starts outside"),
            (
                kernel(KERNEL_BASE + LOWEST, &[(LOWEST, 100, 4096)], Some(DYNAMIC)),
                "fixing up",
            ),
            (
                kernel(KERNEL_BASE + 0x1000, &[(0x1000, 1, 4096)], None),
                "does not fit",
            ),
            (
                kernel(KERNEL_BASE + LOWEST, &[(LOWEST, 1, HIGHEST)], None),
                "does not fit",
            ),
            (
                kernel(KERNEL_BASE + LOWEST, &[(LOWEST, 50, 10)], None),
                "damaged",
            ),
            (
                kernel(
                    KERNEL_BASE + LOWEST,
                    &[(LOWEST, 1, 8192), (LOWEST + 4096, 1, 10)],
                    None,
                ),
                "overlap",
            ),
            (kernel(KERNEL_BASE + LOWEST, &[], None), "nothing to load"),
        ] {
            assert!(plan(&file).unwrap_err().contains(why), "{why}");
        }
        let mut cut = good(KERNEL_BASE + LOWEST);
        cut.truncate(cut.len() - 1);
        assert!(plan(&cut).unwrap_err().contains("damaged"));
        let mut lying = good(KERNEL_BASE + LOWEST);
        lying[64 + 16] ^= 0x10; // virtual address not KERNEL_BASE + physical
        assert!(plan(&lying).unwrap_err().contains("damaged"));
    }
}
