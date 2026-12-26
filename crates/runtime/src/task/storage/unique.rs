use super::{StoredTaskType, TaskStoreError};
use crate::task::entry::{StoredOutcome, StoredResult};
use crate::task::{TaskOptionsError, TaskStatus};
use std::time::Duration;

/// 唯一键业务部分的字节上限；存储只保存它与 Task 名字派生的摘要。
pub const MAX_UNIQUE_KEY_BYTES: usize = 256;

/// 唯一键窗口的上限，一年足够覆盖「每年一次」的业务；更长的窗口用幂等键或业务表表达。
pub const MAX_UNIQUE_PERIOD: Duration = Duration::from_secs(365 * 86_400);

/// 一次提交的唯一键、阶段与窗口；同名 Task 同键的记录处在挡住新提交的阶段、且窗口未过时，再提交按 `conflict` 处置。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Unique {
    key: String,
    policy: UniquePolicy,
    period: Option<Duration>,
    conflict: UniqueConflict,
}

impl Unique {
    /// 键是 1..=256 字节；存储只保存摘要，内容不受限。
    pub fn new(key: impl Into<String>, policy: UniquePolicy) -> Result<Self, TaskOptionsError> {
        let key = key.into();
        if key.is_empty() || key.len() > MAX_UNIQUE_KEY_BYTES {
            return Err(TaskOptionsError::InvalidUniqueKey);
        }
        Ok(Self {
            key,
            policy,
            period: None,
            conflict: UniqueConflict::Keep,
        })
    }

    /// 设置唯一锁自接纳起的有效窗口（1ms..=365 天，整毫秒）；窗口到期后放行同键新提交，`None` 表示持续至策略阶段结束。
    pub fn with_period(mut self, period: Option<Duration>) -> Result<Self, TaskOptionsError> {
        if let Some(period) = period {
            let whole_ms = period.subsec_nanos() % 1_000_000 == 0;
            if period.is_zero() || period > MAX_UNIQUE_PERIOD || !whole_ms {
                return Err(TaskOptionsError::InvalidUniquePeriod);
            }
        }
        self.period = period;
        Ok(self)
    }

    pub fn with_conflict(mut self, conflict: UniqueConflict) -> Self {
        self.conflict = conflict;
        self
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub const fn policy(&self) -> UniquePolicy {
        self.policy
    }

    pub const fn period(&self) -> Option<Duration> {
        self.period
    }

    pub const fn conflict(&self) -> UniqueConflict {
        self.conflict
    }

    /// 由任务声明名与业务键派生存储层唯一键描述符；普通提交、后继落盘与定时任务触发共用这一换算。
    pub(crate) fn to_key(
        &self,
        task_name: &str,
        result_ttl: Duration,
    ) -> Result<UniqueKey, TaskStoreError> {
        let bytes = postcard::to_stdvec(&(task_name, self.key()))
            .map_err(|_| TaskStoreError::InvalidRecord)?;
        Ok(UniqueKey {
            digest: blake3::derive_key("kxed.task.storage.unique.v1", &bytes),
            policy: self.policy(),
            period: self.period(),
            replace: (self.conflict() == UniqueConflict::Replace).then_some(result_ttl),
        })
    }
}

/// 同键持有者仍处于阻塞阶段且窗口未到期时的新提交冲突策略。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UniqueConflict {
    /// 跳过入队并返回当前持有者的任务句柄。
    #[default]
    Keep,
    /// 若当前持有者处于待执行阶段（`Scheduled` 或 `Queued`，含等待重试）则取消它并接纳新提交；已开始执行时退化为 `Keep`。
    Replace,
}

/// 同名任务下相同唯一键阻塞后续提交的生命周期阶段。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UniquePolicy {
    /// 同键记录处于待执行阶段（`Scheduled` 或 `Queued`，含等待重试）时拒绝重复入队；进入执行后放行同键新提交。
    UntilStarted,
    /// 同键记录进入终态前拒绝重复入队。
    #[default]
    UntilFinished,
}

/// 存储层唯一键描述符：由任务名与业务键派生摘要，不同任务类型的同名业务键互不干扰。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UniqueKey {
    pub digest: [u8; 32],
    pub policy: UniquePolicy,
    /// 本条记录持有的锁从接纳起有效多久，`None` 不限；由存储时钟判定。
    pub period: Option<Duration>,
    /// `Some` 表示启用 `UniqueConflict::Replace`：原持有者尚未开始执行时将其取消并按该时长保留取消结果。
    pub replace: Option<Duration>,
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

/// 按任务声明编码取消结果供句柄校验类型；`UniqueConflict::Replace` 替换待执行持有者时与取消命令写入同一编码。
pub fn cancelled_result(task_type: &StoredTaskType) -> Result<bytes::Bytes, TaskStoreError> {
    let result = StoredResult {
        kind: task_type.kind,
        version: task_type.version,
        outcome: StoredOutcome::Cancelled,
    };
    crate::task::codec::encode_bounded(&result, crate::task::MIN_ENCODED_RESULT_BYTES)
        .map_err(|_| TaskStoreError::InvalidRecord)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policies_block_until_their_stage_ends() {
        let started = UniqueKey {
            digest: [0; 32],
            policy: UniquePolicy::UntilStarted,
            period: None,
            replace: None,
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
    fn periods_are_whole_milliseconds_up_to_a_year() {
        let unique = || Unique::new("k", UniquePolicy::UntilFinished).unwrap();
        for valid in [Duration::from_millis(1), MAX_UNIQUE_PERIOD] {
            assert_eq!(
                unique().with_period(Some(valid)).unwrap().period(),
                Some(valid)
            );
        }
        assert_eq!(unique().with_period(None).unwrap().period(), None);
        for invalid in [
            Duration::ZERO,
            Duration::from_micros(1500),
            MAX_UNIQUE_PERIOD + Duration::from_millis(1),
        ] {
            assert_eq!(
                unique().with_period(Some(invalid)),
                Err(TaskOptionsError::InvalidUniquePeriod)
            );
        }
    }

    #[test]
    fn unique_keys_hold_one_to_256_bytes() {
        let key = Unique::new("订单:42", UniquePolicy::UntilStarted).unwrap();
        assert_eq!(
            (key.key(), key.policy()),
            ("订单:42", UniquePolicy::UntilStarted)
        );
        assert!(
            Unique::new(
                "a".repeat(MAX_UNIQUE_KEY_BYTES),
                UniquePolicy::UntilFinished
            )
            .is_ok()
        );
        for invalid in [String::new(), "a".repeat(MAX_UNIQUE_KEY_BYTES + 1)] {
            assert_eq!(
                Unique::new(invalid, UniquePolicy::UntilFinished),
                Err(TaskOptionsError::InvalidUniqueKey)
            );
        }
    }
}
