//! 属性测试：覆盖 ZIP 预检对畸形输入零 panic 以及解压总大小/压缩比边界拦截（对应 fix 8a37bf3e6）。

use super::inspect_zip_bytes;
use crate::SpreadsheetError;

struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn usize(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            0
        } else {
            (self.next_u64() as usize) % bound
        }
    }

    fn range(&mut self, low: usize, high_inclusive: usize) -> usize {
        low + self.usize(high_inclusive - low + 1)
    }

    fn bool(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }

    fn bytes(&mut self, max_len: usize) -> Vec<u8> {
        let len = self.range(0, max_len);
        (0..len).map(|_| self.next_u64() as u8).collect()
    }
}

fn run_cases(cases: u64, base_seed: u64, mut f: impl FnMut(&mut Rng, u64)) {
    for case in 0..cases {
        let seed = base_seed.wrapping_add(case.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut rng = Rng::new(seed);
        f(&mut rng, seed);
    }
}

/// 构造一个最小合法 Stored（无压缩）ZIP 归档，用于验证总大小与压缩比门限不变量。
fn build_stored_zip(entries: &[(&str, u32, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();

    for (name, compressed, uncompressed) in entries {
        let offset = out.len() as u32;
        let name_bytes = name.as_bytes();
        // Local File Header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&compressed.to_le_bytes());
        out.extend_from_slice(&uncompressed.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.resize(out.len() + (*compressed as usize), 0x41);

        // Central Directory Header
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&compressed.to_le_bytes());
        central.extend_from_slice(&uncompressed.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);

    // End of Central Directory Record
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn proptest_zip_guard_never_panics_on_arbitrary_bytes() {
    run_cases(256, 0x8a37_bf3e_0001, |rng, _seed| {
        let mut bytes = rng.bytes(512);
        if rng.bool() && bytes.len() >= 22 {
            let pos = rng.range(0, bytes.len() - 22);
            bytes[pos..pos + 4].copy_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        }
        let _ = inspect_zip_bytes(&bytes, 1024 * 1024, 100);
    });
}

#[test]
fn proptest_zip_guard_enforces_decompressed_size_and_ratio_limits() {
    const RATIO_MIN: u64 = 1024 * 1024;
    run_cases(128, 0x8a37_bf3e_0002, |rng, seed| {
        let count = rng.range(1, 5);
        let high_volume = rng.bool();
        let mut names = Vec::with_capacity(count);
        let mut specs = Vec::with_capacity(count);
        let mut total_compressed = 0u64;
        let mut total_uncompressed = 0u64;

        for idx in 0..count {
            names.push(format!("sheet{idx}.xml"));
            let comp = rng.range(1, 64) as u32;
            let uncomp = if high_volume {
                (rng.range(400_000, 1_500_000) as u32).max(comp)
            } else {
                comp.saturating_mul(rng.range(1, 40) as u32)
            };
            total_compressed += u64::from(comp);
            total_uncompressed += u64::from(uncomp);
            specs.push((comp, uncomp));
        }

        let entries: Vec<(&str, u32, u32)> = names
            .iter()
            .zip(specs.iter())
            .map(|(n, &(c, u))| (n.as_str(), c, u))
            .collect();
        let archive = build_stored_zip(&entries);

        let max_bytes = if high_volume {
            rng.range(500_000, 8_000_000) as u64
        } else {
            rng.range(16, 4096) as u64
        };
        let max_ratio = if high_volume {
            rng.range(1_000, 200_000) as u32
        } else {
            rng.range(1, 50) as u32
        };
        let res = inspect_zip_bytes(&archive, max_bytes, max_ratio);

        let exceeds_bytes = total_uncompressed > max_bytes;
        let exceeds_ratio = total_uncompressed > RATIO_MIN
            && (total_uncompressed / total_compressed) > u64::from(max_ratio);
        if exceeds_bytes || exceeds_ratio {
            assert!(
                matches!(res, Err(SpreadsheetError::ZipBomb { .. })),
                "seed={seed}: expected ZipBomb (uncomp={total_uncompressed} max_bytes={max_bytes} comp={total_compressed} max_ratio={max_ratio}), got {res:?}"
            );
        } else {
            let info =
                res.unwrap_or_else(|err| panic!("seed={seed}: valid archive should pass: {err:?}"));
            assert_eq!(info.entry_count, count as u64);
            assert_eq!(info.total_uncompressed_bytes, total_uncompressed);
            assert_eq!(info.total_compressed_bytes, total_compressed);
        }
    });
}
