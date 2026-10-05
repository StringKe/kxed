//! `#[task]` 生成 `KEY` 常量的派生函数：算法本体在 `kxed-core`，Resident 与 dispatch 用同一份实现。

/// 不分配给业务 Task 的键：远端执行帧用键 0 区分带租约的帧。
pub const RESERVED_TASK_KEY_MAX: u64 = 31;

/// 把 `identity`（`module_path!()` 与类型名拼接）派生成 64 位键。
pub const fn key_of(identity: &str) -> u64 {
    kxed_core::key_of(identity)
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
            assert_eq!(key_of(identity), oracle.finish());
        }
    }
}
