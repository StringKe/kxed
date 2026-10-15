use crate::TaskOptionsError;

/// 互斥键的字节上限；键进入 SQL 主键与 Redis hash field。
pub const MAX_EXCLUSIVE_KEY_BYTES: usize = 128;

/// 同键已有 Task 在执行时，后到的这一条怎么处置。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ExclusivePolicy {
    /// 留在队列里，等同键的那一条结束后再执行。
    #[default]
    Queue,
    /// 不执行，直接以 `TaskStatus::Cancelled` 结束。
    Skip,
}

/// 一条 Task 的互斥键与处置方式；同一 namespace 内同键的 Task 同一时刻至多一条在执行。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Exclusive {
    key: String,
    policy: ExclusivePolicy,
}

impl Exclusive {
    /// 键是 1..=128 字节的可见 ASCII，不含空白：各后端对它的比较因此都按字节进行。
    pub fn new(key: impl Into<String>, policy: ExclusivePolicy) -> Result<Self, TaskOptionsError> {
        let key = key.into();
        if !valid_key(&key) {
            return Err(TaskOptionsError::InvalidExclusiveKey);
        }
        Ok(Self { key, policy })
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub const fn policy(&self) -> ExclusivePolicy {
        self.policy
    }

    pub const fn skips(&self) -> bool {
        matches!(self.policy, ExclusivePolicy::Skip)
    }
}

fn valid_key(key: &str) -> bool {
    (1..=MAX_EXCLUSIVE_KEY_BYTES).contains(&key.len())
        && key.bytes().all(|byte| byte.is_ascii_graphic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_bounded_visible_ascii() {
        let key = Exclusive::new("account:42", ExclusivePolicy::Queue).unwrap();
        assert_eq!(
            (key.key(), key.policy(), key.skips()),
            ("account:42", ExclusivePolicy::Queue, false)
        );
        assert!(
            Exclusive::new("a".repeat(MAX_EXCLUSIVE_KEY_BYTES), ExclusivePolicy::Skip)
                .unwrap()
                .skips()
        );
        for invalid in [
            String::new(),
            "a b".into(),
            "账户".into(),
            "a".repeat(MAX_EXCLUSIVE_KEY_BYTES + 1),
        ] {
            assert_eq!(
                Exclusive::new(invalid, ExclusivePolicy::Queue),
                Err(TaskOptionsError::InvalidExclusiveKey)
            );
        }
    }
}
