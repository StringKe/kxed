//! 批量幂等子键派生：结合 domain、原始 `Idempotency-Key` 与批内序号，经确定性 SHA-256 生成短定长纯 ASCII 子键。

use sha2::{Digest, Sha256};

/// 为批量请求中的第 `index` 条子调用确定性派生独立子幂等键（`prefix` + 64 字节小写十六进制 SHA-256）。
pub(crate) fn derive_batch_key(
    domain: &[u8],
    prefix: &str,
    base_key: &str,
    index: usize,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(domain);
    hasher.update((base_key.len() as u64).to_be_bytes());
    hasher.update(base_key.as_bytes());
    hasher.update((index as u64).to_be_bytes());

    let digest = hasher.finalize();
    let hex = const_hex::encode(digest);
    let mut derived = String::with_capacity(prefix.len() + hex.len());
    derived.push_str(prefix);
    derived.push_str(&hex);
    derived
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derive_batch_key_is_deterministic_fixed_hex_and_collision_free() {
        use crate::proptest_support::run_cases;

        const CHARS: &[char] = &['a', 'b', '0', '1', '-', '_', ':', '/', '中', ' '];
        run_cases(256, 0x1de3_907e, |rng, seed| {
            let d1 = rng.bytes(16);
            let d2 = rng.bytes(16);
            let prefix = format!("{}:", rng.ident(1, 6));
            let base1 = rng.string_from(CHARS, 0, 32);
            let base2 = rng.string_from(CHARS, 0, 32);
            let i1 = rng.usize(1000);
            let i2 = rng.usize(1000);

            let k1 = derive_batch_key(&d1, &prefix, &base1, i1);
            let k1_again = derive_batch_key(&d1, &prefix, &base1, i1);
            assert_eq!(k1, k1_again, "seed={seed}");
            assert_eq!(k1.len(), prefix.len() + 64, "seed={seed}");
            assert!(k1.starts_with(&prefix), "seed={seed}");
            assert!(
                k1[prefix.len()..]
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "seed={seed} non-hex suffix in {k1}"
            );

            let k_other_idx = derive_batch_key(&d1, &prefix, &base1, i1.wrapping_add(1));
            assert_ne!(k1, k_other_idx, "seed={seed} distinct index must differ");

            if d1 != d2 {
                let k_other_dom = derive_batch_key(&d2, &prefix, &base1, i1);
                assert_ne!(k1, k_other_dom, "seed={seed} distinct domain must differ");
            }
            if base1 != base2 {
                let k_other_base = derive_batch_key(&d1, &prefix, &base2, i1);
                assert_ne!(
                    k1, k_other_base,
                    "seed={seed} distinct base_key must differ"
                );
            }

            if !base1.is_empty() && d1.len() < 16 {
                let mut shifted_dom = d1.clone();
                shifted_dom.push(base1.as_bytes()[0]);
                if let Ok(shifted_base) = std::str::from_utf8(&base1.as_bytes()[1..]) {
                    let k_shifted = derive_batch_key(&shifted_dom, &prefix, shifted_base, i1);
                    assert_ne!(k1, k_shifted, "seed={seed} boundary shift collided");
                }
            }
            let _ = i2;
        });
    }
}
