//! handler 内按任意 key（账户、租户、操作）限流，与 HTTP 层同一个后端与 GCRA 算法。

mod process;
#[cfg(feature = "storage-redis")]
mod shared;
mod status;
#[cfg(test)]
mod tests;

#[cfg(feature = "storage-redis")]
pub(crate) use status::emission_micros;
pub use status::RateStatus;

use crate::layer::RateStage;
use crate::SecurityConfig;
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
/// 与 HTTP 层计数后端不可用时的 503 给同一个 `Retry-After`。
const UNAVAILABLE_RETRY: Duration = Duration::from_secs(1);

/// 一个计数器的定义：`name` 加速率与 burst 共同确定计数器，同名不同数值是两个计数器。
/// 速率是 `period` 内补回 `count` 次，`burst` 是最多攒下的次数；`per_minute("sms", 1, 1)` 即每分钟 1 次。
/// 构造函数是 `const fn`，配额写成 `const` 时数值非法在编译期报错；运行期拼出的配额用 [`RateQuota::try_per`]。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RateQuota {
    name: Cow<'static, str>,
    count: u32,
    period: Duration,
    burst: u32,
}

impl RateQuota {
    /// 每秒补回 `requests_per_second` 次；校验规则与失败方式见 [`RateQuota::per`]。
    pub const fn new(name: &'static str, requests_per_second: u32, burst: u32) -> Self {
        Self::per(name, requests_per_second, Duration::from_secs(1), burst)
    }

    /// 每分钟补回 `count` 次，适合验证码短信、登录尝试这类低频限额。
    pub const fn per_minute(name: &'static str, count: u32, burst: u32) -> Self {
        Self::per(name, count, Duration::from_secs(60), burst)
    }

    /// 每小时补回 `count` 次。
    pub const fn per_hour(name: &'static str, count: u32, burst: u32) -> Self {
        Self::per(name, count, Duration::from_secs(3_600), burst)
    }

    /// 每 `period` 补回 `count` 次。`name` 1..=128 bytes、不含空白与控制字符；`count` 与 `burst` 为 `1..=1000000`；
    /// `period` 为 1 秒到 24 小时，且 `period / count` 不小于 1 微秒。不合规时 panic，写在 `const` 里即编译错误。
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

    /// 与 [`RateQuota::per`] 同一校验，名字或数值来自运行期时用它，不合规返回 `RateQuotaError`。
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

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn count(&self) -> u32 {
        self.count
    }

    pub fn period(&self) -> Duration {
        self.period
    }

    pub fn burst(&self) -> u32 {
        self.burst
    }

    /// 相邻两次补回的间隔，即 GCRA 的发放间隔。
    pub(crate) fn emission(&self) -> Duration {
        crate::config::emission(self.period, self.count)
    }
}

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

const fn valid(name: &[u8], count: u32, period: Duration, burst: u32) -> bool {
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
    let period = period.as_nanos();
    matches!(count, 1..=MAX_RATE)
        && matches!(burst, 1..=MAX_RATE)
        && matches!(period, MIN_PERIOD_NANOS..=MAX_PERIOD_NANOS)
        && period / count as u128 >= 1_000
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateLimitError {
    /// 超出额度，等待 `retry_after` 后再试。
    Limited { retry_after: Duration },
    /// 计数后端不可用（Redis 出错或超时、进程内计数表已满）；按拒绝处理，放行会让额度失效。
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

/// 超限是已定结局，立即重发得到同样的拒绝，所以是 `Settled` 与 429，不是可重试的 503。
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

/// `SecurityPlugin` 启动时发布到 `AppState`，handler 用 `AppCtxRateLimiter` 的 `ctx.rate_limiter()?` 取得。
#[derive(Clone)]
pub struct RateLimiter {
    backend: Arc<Backend>,
    kind: &'static str,
}

enum Backend {
    Process(process::Limiters),
    #[cfg(feature = "storage-redis")]
    Shared(shared::SharedCounter),
}

impl RateLimiter {
    /// 与 HTTP 层选同一个后端：HTTP 层用 Redis 计数时这里也用，否则在进程内计数。
    pub(crate) fn for_stage(
        ctx: &PluginRun,
        stage: &RateStage,
        config: &SecurityConfig,
    ) -> PluginResult<Self> {
        #[cfg(feature = "storage-redis")]
        if let RateStage::Shared(_) = stage {
            let pool = ctx.require_state::<kxed_plugin_redis::RedisPool>()?;
            let counter = shared::SharedCounter::new(
                pool.as_ref().clone(),
                config.rate_limit.backend_timeout,
            );
            return Ok(Self {
                backend: Arc::new(Backend::Shared(counter)),
                kind: "redis",
            });
        }
        let _ = (ctx, stage, config);
        Ok(Self::process_local())
    }

    /// 进程内计数，供自建 host 或单测在没有 `SecurityPlugin` 时使用；每次调用都是一份新的独立计数，按请求构造等于不限流。
    pub fn process_local() -> Self {
        Self {
            backend: Arc::new(Backend::Process(process::Limiters::default())),
            kind: "process",
        }
    }

    /// 按 `quota` 为 `key` 扣一次额度；`key` 应取自已认证的主体或服务端确定的值。
    pub async fn check(&self, quota: &RateQuota, key: &str) -> Result<(), RateLimitError> {
        self.hit(quota, key, 1).await.map(drop)
    }

    /// 只查不扣：返回 `key` 现在的剩余次数与下一次能扣到的等待时间，只在后端不可用时出错。
    pub async fn peek(&self, quota: &RateQuota, key: &str) -> Result<RateStatus, RateLimitError> {
        match self.backend.as_ref() {
            Backend::Process(limiters) => limiters.peek(quota, key),
            #[cfg(feature = "storage-redis")]
            Backend::Shared(counter) => counter.hit(quota, key, 0).await,
        }
    }

    /// 扣 `cost` 次并返回扣后的额度；放不下时整笔不扣，返回 `Limited`。`cost` 为 0 等同 `peek`，
    /// 大于 `burst` 时额度回满也放不下，直接返回 `Limited`，不访问后端。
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
            #[cfg(feature = "storage-redis")]
            Backend::Shared(counter) => counter.hit(quota, key, cost).await,
        }
    }

    /// 原子地退回 `count` 次并返回退回后的额度，最多回到满额，例如登录成功后退回查库前占的一次。
    /// 读、回拨与写回不分步，与同一 key 的并发扣减不会互相覆盖；`count` 为 0 等同 `peek`。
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
            #[cfg(feature = "storage-redis")]
            Backend::Shared(counter) => counter.refund(quota, key, count).await,
        }
    }

    /// 清掉 `key` 在 `quota` 下的计数，之后立即回到满额，例如登录成功后清掉失败次数。
    pub async fn clear(&self, quota: &RateQuota, key: &str) -> Result<(), RateLimitError> {
        match self.backend.as_ref() {
            Backend::Process(limiters) => {
                limiters.clear(quota, key);
                Ok(())
            }
            #[cfg(feature = "storage-redis")]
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
