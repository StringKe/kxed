use super::MAX_RETRY_BACKOFF;
use crate::task::TaskId;
use kxed_core::FailureClass;
use std::time::Duration;

mod wire;

const EXPONENTIAL: u8 = 1;
const IDEMPOTENT: u8 = 2;
const STEPS: u8 = 4;

/// [`RetryPolicy::steps`] 的退避表至多几项，与 attempt 上限相同：更长的表用不到。
const MAX_RETRY_STEPS: usize = super::MAX_RETRY_ATTEMPTS as usize;

/// 重试只看失败分类：缺省 `none()` 不重试，`fixed`、`exponential` 与 `steps` 的普通档只重试确定没执行的 attempt，`idempotent()` 档再加上结果未知的 attempt。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryPolicy {
    pub(super) max_attempts: u32,
    pub(super) backoff: Duration,
    pub(super) attempt_timeout: Option<Duration>,
    pub(super) flags: u8,
    steps: [Duration; MAX_RETRY_STEPS],
    /// 退避表的项数；表为空或超过上限时记成 0 或 `u8::MAX`，提交时报 `InvalidRetryPolicy`。
    step_count: u8,
}

impl RetryPolicy {
    pub const fn none() -> Self {
        Self::fixed(1, Duration::ZERO)
    }

    /// 只重试错误分类为 `NotExecuted` 的 attempt。越界值在提交时报 `TaskOptionsError`。
    pub const fn fixed(max_attempts: u32, backoff: Duration) -> Self {
        Self {
            max_attempts,
            backoff,
            attempt_timeout: None,
            flags: 0,
            steps: [Duration::ZERO; MAX_RETRY_STEPS],
            step_count: 0,
        }
    }

    /// 第 n 次重试前等待 `initial × 2^(n-1)`，封顶 `MAX_RETRY_BACKOFF`，再叠加与 `fixed` 相同的抖动。
    pub const fn exponential(max_attempts: u32, initial: Duration) -> Self {
        let mut policy = Self::fixed(max_attempts, initial);
        policy.flags |= EXPONENTIAL;
        policy
    }

    /// 第 n 次重试前等待 `steps[n-1]`，表用完后一直取最后一项，再叠加与 `fixed` 相同的抖动；`max_attempts` 仍是总次数上限。
    /// 表为空、多于 16 项或某一项超过 `MAX_RETRY_BACKOFF` 时在提交时报 `TaskOptionsError`。
    pub const fn steps(max_attempts: u32, steps: &[Duration]) -> Self {
        let first = if steps.is_empty() {
            Duration::ZERO
        } else {
            steps[0]
        };
        let mut policy = Self::fixed(max_attempts, first);
        policy.flags |= STEPS;
        if steps.len() > MAX_RETRY_STEPS {
            policy.step_count = u8::MAX;
            return policy;
        }
        let mut index = 0;
        while index < steps.len() {
            policy.steps[index] = steps[index];
            index += 1;
        }
        policy.step_count = steps.len() as u8;
        policy
    }

    /// 结果未知（handler 可能已运行）的 attempt 也重试；handler 用 `TaskCtx::delivery_key` 对外部副作用去重。
    pub const fn idempotent(mut self) -> Self {
        self.flags |= IDEMPOTENT;
        self
    }

    pub const fn is_idempotent(self) -> bool {
        self.flags & IDEMPOTENT != 0
    }

    /// 10 次 attempt、500ms 起的指数退避、`idempotent` 档，与 `#[on(E, durable)]` 投递同一策略。
    pub const fn at_least_once() -> Self {
        Self::exponential(10, Duration::from_millis(500)).idempotent()
    }

    pub const fn with_attempt_timeout(mut self, timeout: Duration) -> Self {
        self.attempt_timeout = Some(timeout);
        self
    }

    pub const fn max_attempts(self) -> u32 {
        self.max_attempts
    }

    /// 基础退避；`steps` 的策略是表的第一项。
    pub const fn backoff(self) -> Duration {
        self.backoff
    }

    pub const fn is_exponential(self) -> bool {
        self.flags & EXPONENTIAL != 0
    }

    pub const fn attempt_timeout(self) -> Option<Duration> {
        self.attempt_timeout
    }

    /// 第 `attempt` 次失败（从 0 计）之后是否还要再跑一次。
    pub(crate) fn retries_after(self, class: FailureClass, attempt: u32) -> bool {
        class.can_retry(self.is_idempotent()) && attempt.saturating_add(1) < self.max_attempts
    }

    pub(super) const fn flags(self) -> u8 {
        self.flags
    }

    /// `steps` 的退避表；其他策略为空。
    pub(crate) fn step_table(&self) -> &[Duration] {
        let count = usize::from(self.step_count).min(MAX_RETRY_STEPS);
        &self.steps[..count]
    }

    /// 标志位只含已知的几种，退避表与 STEPS 位一致，且不与指数退避同时出现。
    pub(super) fn valid_flags(self) -> bool {
        let stepped = self.flags & STEPS != 0;
        let count = usize::from(self.step_count);
        self.flags & !(EXPONENTIAL | IDEMPOTENT | STEPS) == 0
            && !(stepped && self.is_exponential())
            && stepped == (count > 0)
            && count <= MAX_RETRY_STEPS
    }

    /// 基础退避与退避表里最长的一项，提交时与 `MAX_RETRY_BACKOFF` 比较。
    pub(super) fn longest_backoff(self) -> Duration {
        self.step_table()
            .iter()
            .copied()
            .fold(self.backoff, Duration::max)
    }

    /// 第 `attempt` 次尝试前的实际等待：在基础退避之上叠加最多 25% 的抖动，只延后不提前。
    /// 熵源是 `TaskId` 与 `attempt`，同批失败的任务不会在同一刻重试，同一任务的节奏仍可复现。
    pub fn delay(self, id: TaskId, attempt: u32) -> Duration {
        let base = self.base_delay(attempt);
        if base.is_zero() {
            return Duration::ZERO;
        }
        let mut hasher = blake3::Hasher::new_derive_key("kxed.task.retry.jitter.v1");
        hasher.update(id.as_bytes());
        hasher.update(&attempt.to_be_bytes());
        let digest = hasher.finalize();
        let word = u64::from_be_bytes(digest.as_bytes()[..8].try_into().expect("8 bytes"));
        base.saturating_add((base / 4).mul_f64(word as f64 / u64::MAX as f64))
    }

    fn base_delay(self, attempt: u32) -> Duration {
        if let Some(last) = self.step_table().len().checked_sub(1) {
            let index = usize::try_from(attempt.saturating_sub(1)).unwrap_or(usize::MAX);
            return self.step_table()[index.min(last)];
        }
        if !self.is_exponential() {
            return self.backoff;
        }
        let shift = attempt.saturating_sub(1).min(63);
        let factor = 1u64 << shift;
        let nanos = self.backoff.as_nanos().saturating_mul(u128::from(factor));
        let cap = MAX_RETRY_BACKOFF.as_nanos();
        Duration::from_nanos(nanos.min(cap) as u64)
    }
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self::none()
    }
}
