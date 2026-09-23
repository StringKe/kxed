//! `#[task]` 生成 `KIND` 常量的打分函数：算法本体在 `kxed-core`（同一份实现
//! 也供 `kxed-resident` 经宏展开复用），这里只持有 Task 自己的保留段边界。

/// Task kind 的保留段上限：与 `kxed_fabric::KIND_RESERVED` 数值相同，但
/// Task 不依赖 Fabric，因此单独持有一份；权威校验在
/// [`crate::declaration::validate_registry`]，这里只是打分时的启发式下限。
pub const RESERVED_TASK_KIND_MAX: u16 = 31;

/// 把 `identity`（`module_path!()` 与类型名拼接）派生成 wire kind。
pub const fn kind_of(identity: &str) -> u16 {
    kxed_core::kind_of(identity, RESERVED_TASK_KIND_MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::Hasher;

    #[test]
    fn const_hash_matches_xxhash64_seed_zero() {
        for identity in [
            "a",
            "module::Task",
            "exactly-thirty-two-byte-identity!",
            "an identity longer than thirty two bytes for the long lane",
        ] {
            let mut oracle = twox_hash::XxHash64::with_seed(0);
            oracle.write(identity.as_bytes());
            let mut expected = oracle.finish() as u16;
            if expected <= RESERVED_TASK_KIND_MAX {
                expected = expected.wrapping_add(RESERVED_TASK_KIND_MAX + 1);
            }
            assert_eq!(kind_of(identity), expected);
        }
    }
}
