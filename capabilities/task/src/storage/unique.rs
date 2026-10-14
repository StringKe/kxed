use crate::TaskStatus;

/// 唯一键业务部分的字节上限；存储只保存它与 Task 名字派生的摘要。
pub const MAX_UNIQUE_KEY_BYTES: usize = 256;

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
}
