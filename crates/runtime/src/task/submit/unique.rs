use super::Submit;
use crate::task::storage::Unique;
use crate::task::{TaskOptionsError, TaskSpec, UniqueConflict, UniquePolicy};
use std::time::Duration;

impl<T: TaskSpec> Submit<'_, T> {
    /// 设置跨进程唯一键：同名任务在唯一锁生效阶段内跳过重复入队并返回现有任务句柄；仅替换 `#[task(unique = ..)]` 的键值。
    pub fn unique(mut self, key: impl Into<String>) -> Self {
        self.unique.key(key.into());
        self
    }

    /// 设置跨进程唯一键并将锁保持至任务开始执行。
    pub fn unique_until_started(mut self, key: impl Into<String>) -> Self {
        self.unique.policy(key.into(), UniquePolicy::UntilStarted);
        self
    }

    /// 设置跨进程唯一键并将锁保持至任务进入终态。
    pub fn unique_until_finished(mut self, key: impl Into<String>) -> Self {
        self.unique.policy(key.into(), UniquePolicy::UntilFinished);
        self
    }

    /// 设置唯一锁自接纳起算的有效时长（1ms..=365 天，按存储时钟判定），窗口到期后放行同键新提交。
    pub fn unique_period(mut self, period: Duration) -> Self {
        self.unique.period(period);
        self
    }

    /// 同键的那一条仍挡着时的处置：`Keep`（缺省）返回它，`Replace` 在它还没开始执行时取消它并让这一条入队。覆盖 `#[task(unique_on_conflict = ..)]`。
    pub fn unique_on_conflict(mut self, conflict: UniqueConflict) -> Self {
        self.unique.conflict(conflict);
        self
    }
}

/// 一次提交的唯一键设置：取自声明，提交处的 `.unique*(..)` 逐项覆盖，`.await` 时才校验并组成 `Unique`。
#[derive(Default)]
pub(crate) struct UniqueTerms {
    key: Option<String>,
    policy: UniquePolicy,
    period: Option<Duration>,
    conflict: UniqueConflict,
}

impl UniqueTerms {
    pub(crate) fn declared<T: TaskSpec>(task: &T) -> Self {
        Self {
            key: task.unique_key(),
            policy: T::UNIQUE_POLICY,
            period: T::UNIQUE_PERIOD,
            conflict: T::UNIQUE_CONFLICT,
        }
    }

    pub(super) fn key(&mut self, key: String) {
        self.key = Some(key);
    }

    pub(super) fn policy(&mut self, key: String, policy: UniquePolicy) {
        self.key = Some(key);
        self.policy = policy;
    }

    pub(super) fn period(&mut self, period: Duration) {
        self.period = Some(period);
    }

    pub(super) fn conflict(&mut self, conflict: UniqueConflict) {
        self.conflict = conflict;
    }

    /// 窗口与冲突处置只修饰唯一键，没有键时写了它们是代码里的疏漏，不静默忽略。
    pub(crate) fn build(self) -> Result<Option<Unique>, TaskOptionsError> {
        let Some(key) = self.key else {
            if self.period.is_some() || self.conflict != UniqueConflict::Keep {
                return Err(TaskOptionsError::UniqueTermsWithoutKey);
            }
            return Ok(None);
        };
        Unique::new(key, self.policy)?
            .with_period(self.period)
            .map(|unique| unique.with_conflict(self.conflict))
            .map(Some)
    }
}
