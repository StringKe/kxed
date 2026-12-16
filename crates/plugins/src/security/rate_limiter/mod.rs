//! 业务层按主体（账户、租户、操作）限流，与 HTTP 边界限流复用同一后端与 GCRA 算法。

mod dynamic;
pub(crate) mod procedure;
mod process;
#[cfg(feature = "security-redis")]
mod shared;
mod status;
mod table;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_dynamic;

pub use dynamic::RateBudget;
#[cfg(feature = "security-redis")]
pub(crate) use status::emission_micros;
pub use status::RateStatus;

use crate::security::layer::RateStage;
use crate::security::SecurityConfig;
use kxed_core::plugin::{PluginResult, PluginRun};
use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

const MAX_RATE: u32 = 1_000_000;
const MAX_NAME_BYTES: usize = 128;
const MIN_PERIOD_NANOS: u128 = 1_000_000_000;
const MAX_PERIOD_NANOS: u128 = 86_400 * MIN_PERIOD_NANOS;
const UNAVAILABLE_RETRY: Duration = Duration::from_secs(1);

/// 业务限流配额定义，由 `name`、周期补充次数 `count`、周期 `period` 与突发上限 `burst` 共同唯一标识一个计数器。
/// `const fn` 构造器支持在编译期拦截非法配额参数；运行期动态构造请使用 [`RateQuota::try_per`]。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RateQuota {
    name: Cow<'static, str>,
    count: u32,
    period: Duration,
    burst: u32,
}

impl RateQuota {
    /// 定义每秒补充 `requests_per_second` 次、突发上限 `burst` 的配额。
    pub const fn new(name: &'static str, requests_per_second: u32, burst: u32) -> Self {
        Self::per(name, requests_per_second, Duration::from_secs(1), burst)
    }

    /// 定义每分钟补充 `count` 次、突发上限 `burst` 的配额。
    pub const fn per_minute(name: &'static str, count: u32, burst: u32) -> Self {
        Self::per(name, count, Duration::from_secs(60), burst)
    }

    /// 定义每小时补充 `count` 次、突发上限 `burst` 的配额。
    pub const fn per_hour(name: &'static str, count: u32, burst: u32) -> Self {
        Self::per(name, count, Duration::from_secs(3_600), burst)
    }

    /// 定义每 `period` 补充 `count` 次、突发上限 `burst` 的配额。
    /// 要求 `name` 为 `1..=128` 字节且不含空白或控制字符，`count` 与 `burst` 在 `1..=1000000` 内，`period` 在 `1s..=24h` 内且单次间隔 `>= 1us`；违例时直接 panic。
    pub const fn per(name: &'static str, count: u32, period: Duration, burst: u32) -> Self {
        if !valid(name.as_bytes(), count, period, burst) {
            panic!("{}", INVALID_QUOTA);
        }
        Self {
            name: Cow::Borrowed(name),
            count,
            period,
            burst,
        }
    }

    /// 按与 [`RateQuota::per`] 相同的规则动态校验并构造配额，参数不合规时返回 [`RateQuotaError`]。
    pub fn try_per(
        name: impl Into<Cow<'static, str>>,
        count: u32,
        period: Duration,
        burst: u32,
    ) -> Result<Self, RateQuotaError> {
        let name = name.into();
        if !valid(name.as_bytes(), count, period, burst) {
            return Err(RateQuotaError);
        }
        Ok(Self {
            name,
            count,
            period,
            burst,
        })
    }

    /// 返回配额名称。
    pub fn name(&self) -> &str {
        &self.name
    }

    /// 返回每个周期内补充的次数。
    pub fn count(&self) -> u32 {
        self.count
    }

    /// 返回配额补充周期。
    pub fn period(&self) -> Duration {
        self.period
    }

    /// 返回允许累积的最大突发次数。
    pub fn burst(&self) -> u32 {
        self.burst
    }

    pub(crate) fn emission(&self) -> Duration {
        crate::security::config::emission(self.period, self.count)
    }
}

/// [`RateQuota::try_per`] 参数不满足名称或速率边界时返回的错误。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RateQuotaError;

impl fmt::Display for RateQuotaError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(INVALID_QUOTA)
    }
}

impl std::error::Error for RateQuotaError {}

const INVALID_QUOTA: &str = "rate quota name must be 1..=128 bytes without whitespace or control characters, count and burst must be in 1..=1000000, and the period must be 1s..=24h with at least 1us per request";

pub(super) const fn valid_name(name: &[u8]) -> bool {
    if name.is_empty() || name.len() > MAX_NAME_BYTES {
        return false;
    }
    let mut index = 0;
    while index < name.len() {
        if name[index] <= 0x20 || name[index] == 0x7f {
            return false;
        }
        index += 1;
    }
    true
}

pub(super) const fn valid_rate(count: u32, period: Duration, burst: u32) -> bool {
    let period = period.as_nanos();
    matches!(count, 1..=MAX_RATE)
        && matches!(burst, 1..=MAX_RATE)
        && matches!(period, MIN_PERIOD_NANOS..=MAX_PERIOD_NANOS)
        && period / count as u128 >= 1_000
}

const fn valid(name: &[u8], count: u32, period: Duration, burst: u32) -> bool {
    valid_name(name) && valid_rate(count, period, burst)
}

/// [`RateLimiter`] 执行限流检查或状态变更的错误类型，支持通过 `?` 直接转换为 [`AppErr`]。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateLimitError {
    /// 超出配额上限，映射为带 `Retry-After` 的 429 `rate_limited`。
    Limited { retry_after: Duration },
    /// 计数后端故障、超时或进程内计数表满载，按故障关闭原则映射为 503 `rate_limit_unavailable`。
    Unavailable,
}

impl fmt::Display for RateLimitError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limited { .. } => formatter.write_str("rate limit exceeded"),
            Self::Unavailable => formatter.write_str("rate limit backend unavailable"),
        }
    }
}

impl std::error::Error for RateLimitError {}

impl CallFailure for RateLimitError {
    fn code(&self) -> &'static str {
        match self {
            Self::Limited { .. } => "rate_limited",
            Self::Unavailable => "rate_limit_unavailable",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Limited { .. } => FailureClass::Settled,
            Self::Unavailable => FailureClass::NotExecuted,
        }
    }
}

impl From<RateLimitError> for AppErr {
    fn from(value: RateLimitError) -> Self {
        match value {
            RateLimitError::Limited { retry_after } => {
                call_failure_error_of(&value, StatusCode::TOO_MANY_REQUESTS)
                    .with_retry_after(retry_after)
            }
            RateLimitError::Unavailable => {
                call_failure_error_of(&value, StatusCode::SERVICE_UNAVAILABLE)
                    .with_retry_after(UNAVAILABLE_RETRY)
            }
        }
    }
}

/// 按业务主体键计数的限流器，由 [`crate::security::SecurityPlugin`] 发布到 `AppState` 并通过 [`crate::security::AppCtxRateLimiter::rate_limiter`] 获取。
#[derive(Clone)]
pub struct RateLimiter {
    backend: Arc<Backend>,
    kind: &'static str,
}

enum Backend {
    Process(process::Limiters),
    #[cfg(feature = "security-redis")]
    Shared(shared::SharedCounter),
}

impl RateLimiter {
    pub(crate) fn for_stage(
        ctx: &PluginRun,
        stage: &RateStage,
        config: &SecurityConfig,
    ) -> PluginResult<Self> {
        #[cfg(feature = "security-redis")]
        if let RateStage::Shared(_) = stage {
            let pool = ctx.require_state::<crate::redis::RedisPool>()?;
            let app = ctx.config::<kxed_core::crypto::AppConfig>()?;
            let key_prefix = crate::security::shared_rate::rate_key_prefix(&app);
            let counter = shared::SharedCounter::new(
                pool.as_ref().clone(),
                config.rate_limit.backend_timeout,
                key_prefix,
            );
            return Ok(Self {
                backend: Arc::new(Backend::Shared(counter)),
                kind: "redis",
            });
        }
        let _ = (ctx, stage, config);
        Ok(Self::process_local())
    }

    /// 构造独立的进程内内存限流器，供单元测试或未挂载 `SecurityPlugin` 的自定义宿主共享复用。
    pub fn process_local() -> Self {
        Self {
            backend: Arc::new(Backend::Process(process::Limiters::default())),
            kind: "process",
        }
    }

    /// 按 `quota` 对主体 `key` 扣减 1 次配额。
    pub async fn check(&self, quota: &RateQuota, key: &str) -> Result<(), RateLimitError> {
        self.hit(quota, key, 1).await.map(drop)
    }

    /// 只读查询主体 `key` 在 `quota` 下的剩余配额与重试等待时长，不修改计数状态。
    pub async fn peek(&self, quota: &RateQuota, key: &str) -> Result<RateStatus, RateLimitError> {
        match self.backend.as_ref() {
            Backend::Process(limiters) => limiters.peek(quota, key),
            #[cfg(feature = "security-redis")]
            Backend::Shared(counter) => counter.hit(quota, key, 0).await,
        }
    }

    /// 原子扣减 `cost` 次配额并返回扣减后的状态；余量不足时整笔拒绝且不扣减（`cost == 0` 等同 [`peek`](Self::peek)）。
    pub async fn hit(
        &self,
        quota: &RateQuota,
        key: &str,
        cost: u32,
    ) -> Result<RateStatus, RateLimitError> {
        if cost == 0 {
            return self.peek(quota, key).await;
        }
        if let Err(retry_after) = status::admit(quota, 0, cost) {
            return Err(RateLimitError::Limited { retry_after });
        }
        match self.backend.as_ref() {
            Backend::Process(limiters) => limiters.hit(quota, key, cost),
            #[cfg(feature = "security-redis")]
            Backend::Shared(counter) => counter.hit(quota, key, cost).await,
        }
    }

    /// 原子退回 `count` 次配额（上限不超过 `burst` 满额），与并发扣减安全互不覆盖。
    pub async fn refund(
        &self,
        quota: &RateQuota,
        key: &str,
        count: u32,
    ) -> Result<RateStatus, RateLimitError> {
        if count == 0 {
            return self.peek(quota, key).await;
        }
        match self.backend.as_ref() {
            Backend::Process(limiters) => limiters.refund(quota, key, count),
            #[cfg(feature = "security-redis")]
            Backend::Shared(counter) => counter.refund(quota, key, count).await,
        }
    }

    /// 清除主体 `key` 在 `quota` 下的计数记录，使其立即恢复至满额。
    pub async fn clear(&self, quota: &RateQuota, key: &str) -> Result<(), RateLimitError> {
        match self.backend.as_ref() {
            Backend::Process(limiters) => {
                limiters.clear(quota, key);
                Ok(())
            }
            #[cfg(feature = "security-redis")]
            Backend::Shared(counter) => counter.clear(quota, key).await,
        }
    }
}

impl fmt::Debug for RateLimiter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RateLimiter")
            .field("backend", &self.kind)
            .finish()
    }
}
