use crate::{TaskOptionsError, TaskStatus};

/// 唯一键业务部分的字节上限；存储只保存它与 Task 名字派生的摘要。
pub const MAX_UNIQUE_KEY_BYTES: usize = 256;

/// 一次提交的唯一键与阶段；同名 Task 同键的记录处在挡住新提交的阶段时，再提交拿回那一条。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Unique {
    key: String,
    policy: UniquePolicy,
}

impl Unique {
    /// 键是 1..=256 字节；存储只保存摘要，内容不受限。
    pub fn new(key: impl Into<String>, policy: UniquePolicy) -> Result<Self, TaskOptionsError> {
        let key = key.into();
        if key.is_empty() || key.len() > MAX_UNIQUE_KEY_BYTES {
            return Err(TaskOptionsError::InvalidUniqueKey);
        }
        Ok(Self { key, policy })
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub const fn policy(&self) -> UniquePolicy {
        self.policy
    }
}

/// 同名 Task 同键的记录在什么阶段内挡住新的提交。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UniquePolicy {
    /// 已有记录还没开始执行（`Scheduled`、`Queued`，含等待重试）时不再入队；开始执行后可以再提交一条。
    UntilStarted,
    /// 已有记录结束前不再入队。
    #[default]
    UntilFinished,
}

/// 存储看到的唯一键：Task 名字与业务键的摘要，不同 Task 的同名业务键互不影响。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UniqueKey {
    pub digest: [u8; 32],
    pub policy: UniquePolicy,
}

impl UniqueKey {
    /// 已有记录的状态码不大于它时挡住新提交：0 `Scheduled`、1 `Queued`，到 5 `Reducing` 为止都未结束。
    pub const fn last_blocking_code(&self) -> u8 {
        match self.policy {
            UniquePolicy::UntilStarted => 1,
            UniquePolicy::UntilFinished => 5,
        }
    }

    pub fn blocks(&self, status: TaskStatus) -> bool {
        match self.policy {
            UniquePolicy::UntilStarted => {
                matches!(status, TaskStatus::Scheduled | TaskStatus::Queued)
            }
            UniquePolicy::UntilFinished => !status.is_terminal(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policies_block_until_their_stage_ends() {
        let started = UniqueKey {
            digest: [0; 32],
            policy: UniquePolicy::UntilStarted,
        };
        let finished = UniqueKey {
            policy: UniquePolicy::UntilFinished,
            ..started
        };
        assert!(started.blocks(TaskStatus::Queued) && !started.blocks(TaskStatus::Running));
        assert!(finished.blocks(TaskStatus::Running) && !finished.blocks(TaskStatus::Failed));
        assert_eq!(
            (started.last_blocking_code(), finished.last_blocking_code()),
            (1, 5)
        );
    }

    #[test]
    fn unique_keys_hold_one_to_256_bytes() {
        let key = Unique::new("订单:42", UniquePolicy::UntilStarted).unwrap();
        assert_eq!(
            (key.key(), key.policy()),
            ("订单:42", UniquePolicy::UntilStarted)
        );
        assert!(Unique::new(
            "a".repeat(MAX_UNIQUE_KEY_BYTES),
            UniquePolicy::UntilFinished
        )
        .is_ok());
        for invalid in [String::new(), "a".repeat(MAX_UNIQUE_KEY_BYTES + 1)] {
            assert_eq!(
                Unique::new(invalid, UniquePolicy::UntilFinished),
                Err(TaskOptionsError::InvalidUniqueKey)
            );
        }
    }
}
