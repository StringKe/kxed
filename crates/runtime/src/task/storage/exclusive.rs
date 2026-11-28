use crate::task::TaskOptionsError;

/// 互斥键字节长度上限；该键作为 SQL 控制行主键与 Redis hash 字段名存储。
pub const MAX_EXCLUSIVE_KEY_BYTES: usize = 128;

/// 同键已有任务正在执行时的冲突处置策略。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ExclusivePolicy {
    /// 留在队列中等待同键在途任务结束后执行。
    #[default]
    Queue,
    /// 跳过执行并直接结算为 `TaskStatus::Cancelled`。
    Skip,
}

/// 任务互斥键与冲突处置策略；同一命名空间内相同互斥键在同一时刻至多一条任务持有执行租约。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Exclusive {
    key: String,
    policy: ExclusivePolicy,
}

impl Exclusive {
    /// 校验并构造互斥配置；键须为 1..=128 字节的不含空白可见 ASCII 字符，确保各存储后端按字节一致比对。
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
