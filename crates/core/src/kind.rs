//! 稳定编号（kind）派生算法：把稳定路径字符串（例如 `module_path!()` 与
//! 类型名拼接出的 identity）哈希成 wire 协议使用的 `u16`。`kxed-task` 与
//! `kxed-resident`（经宏展开）都依赖同一份实现。

const PRIME_1: u64 = 11_400_714_785_074_694_791;
const PRIME_2: u64 = 14_029_467_366_897_019_727;
const PRIME_3: u64 = 1_609_587_929_392_839_161;
const PRIME_4: u64 = 9_650_029_242_287_828_579;
const PRIME_5: u64 = 2_870_177_450_012_600_261;

/// 对 `identity` 做 xxHash64（seed 0）取低 16 位，落在 `[0, reserved_max]`
/// 保留段时向上偏移到保留段之后。`reserved_max` 由调用方传入各自权威的
/// 保留段边界，这里只做打分，不做权威校验。
pub const fn kind_of(identity: &str, reserved_max: u16) -> u16 {
    let mut kind = xxhash64(identity.as_bytes()) as u16;
    if kind <= reserved_max {
        kind = kind.wrapping_add(reserved_max + 1);
    }
    kind
}

/// Task、Resident 与 dispatch 的 64 位稳定键：`identity` 的 xxHash64（seed 0）。
/// 64 位下撞车概率可以忽略，不再需要保留段与人工连号；撞车仍由注册表在启动期拒绝。
pub const fn key_of(identity: &str) -> u64 {
    xxhash64(identity.as_bytes())
}

const fn xxhash64(bytes: &[u8]) -> u64 {
    let len = bytes.len();
    let (mut hash, mut offset) = if len >= 32 {
        long_prefix(bytes)
    } else {
        (PRIME_5, 0)
    };
    hash = hash.wrapping_add(len as u64);
    while offset + 8 <= len {
        hash ^= round(0, read_u64(bytes, offset));
        hash = hash
            .rotate_left(27)
            .wrapping_mul(PRIME_1)
            .wrapping_add(PRIME_4);
        offset += 8;
    }
    if offset + 4 <= len {
        hash ^= (read_u32(bytes, offset) as u64).wrapping_mul(PRIME_1);
        hash = hash
            .rotate_left(23)
            .wrapping_mul(PRIME_2)
            .wrapping_add(PRIME_3);
        offset += 4;
    }
    while offset < len {
        hash ^= (bytes[offset] as u64).wrapping_mul(PRIME_5);
        hash = hash.rotate_left(11).wrapping_mul(PRIME_1);
        offset += 1;
    }
    avalanche(hash)
}

const fn long_prefix(bytes: &[u8]) -> (u64, usize) {
    let mut v1 = PRIME_1.wrapping_add(PRIME_2);
    let mut v2 = PRIME_2;
    let mut v3 = 0;
    let mut v4 = 0_u64.wrapping_sub(PRIME_1);
    let mut offset = 0;
    while offset <= bytes.len() - 32 {
        v1 = round(v1, read_u64(bytes, offset));
        v2 = round(v2, read_u64(bytes, offset + 8));
        v3 = round(v3, read_u64(bytes, offset + 16));
        v4 = round(v4, read_u64(bytes, offset + 24));
        offset += 32;
    }
    let mut hash = v1
        .rotate_left(1)
        .wrapping_add(v2.rotate_left(7))
        .wrapping_add(v3.rotate_left(12))
        .wrapping_add(v4.rotate_left(18));
    hash = merge_round(hash, v1);
    hash = merge_round(hash, v2);
    hash = merge_round(hash, v3);
    hash = merge_round(hash, v4);
    (hash, offset)
}

const fn round(accumulator: u64, lane: u64) -> u64 {
    accumulator
        .wrapping_add(lane.wrapping_mul(PRIME_2))
        .rotate_left(31)
        .wrapping_mul(PRIME_1)
}

const fn merge_round(hash: u64, value: u64) -> u64 {
    (hash ^ round(0, value))
        .wrapping_mul(PRIME_1)
        .wrapping_add(PRIME_4)
}

const fn read_u64(bytes: &[u8], offset: usize) -> u64 {
    (bytes[offset] as u64)
        | (bytes[offset + 1] as u64) << 8
        | (bytes[offset + 2] as u64) << 16
        | (bytes[offset + 3] as u64) << 24
        | (bytes[offset + 4] as u64) << 32
        | (bytes[offset + 5] as u64) << 40
        | (bytes[offset + 6] as u64) << 48
        | (bytes[offset + 7] as u64) << 56
}

const fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    (bytes[offset] as u32)
        | (bytes[offset + 1] as u32) << 8
        | (bytes[offset + 2] as u32) << 16
        | (bytes[offset + 3] as u32) << 24
}

const fn avalanche(mut hash: u64) -> u64 {
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(PRIME_2);
    hash ^= hash >> 29;
    hash = hash.wrapping_mul(PRIME_3);
    hash ^ (hash >> 32)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 端到端的 xxHash64(seed=0) oracle 交叉验证留在 `kxed-task` 的
    // `kind_of` 测试里（它已经带 `twox-hash` dev-dependency）；这里只覆盖
    // 本模块自己就能证明的不变式：保留段偏移和确定性。

    #[test]
    fn bumps_out_of_reserved_segment() {
        for reserved_max in [0_u16, 31, 255] {
            for identity in ["a", "b", "module::Task", "another::Identity"] {
                let kind = kind_of(identity, reserved_max);
                assert!(
                    kind > reserved_max,
                    "kind {kind} must exceed reserved_max {reserved_max}"
                );
            }
        }
    }

    #[test]
    fn key_of_keeps_all_64_bits_of_the_hash() {
        assert_eq!(key_of("stable::Identity"), xxhash64(b"stable::Identity"));
        assert_ne!(key_of("a"), key_of("b"));
    }

    #[test]
    fn is_deterministic_per_identity() {
        assert_eq!(
            kind_of("stable::Identity", 31),
            kind_of("stable::Identity", 31)
        );
        assert_ne!(
            kind_of("stable::Identity", 31),
            kind_of("other::Identity", 31)
        );
    }
}
