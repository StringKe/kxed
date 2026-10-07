//! handler 内按任意 key（账户、租户、操作）限流，与 HTTP 层同一个后端与 GCRA 算法。

mod process;
#[cfg(feature = "redis")]
mod shared;
#[cfg(test)]
mod tests;

use crate::layer::RateStage;
use crate::SecurityConfig;
use kxed_core::plugin::{PluginResult, PluginRun};
use kxed_core::{app_err_of, AppErr, CallFailure, FailureClass, StatusCode};
use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

const MAX_RATE: u32 = 1_000_000;
const MAX_NAME_BYTES: usize = 128;

/// 一个计数器的定义：`name` 加速率与 burst 共同确定计数器，同名不同数值是两个计数器。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RateQuota {
    name: Cow<'static, str>,
    requests_per_second: u32,
    burst: u32,
}

impl RateQuota {
    /// `name` 1..=128 bytes、不含空白与控制字符；速率与 burst 为 `1..=1000000`。
    pub fn new(
        name: impl Into<Cow<'static, str>>,
        requests_per_second: u32,
        burst: u32,
    ) -> Result<Self, InvalidRateQuota> {
        let name = name.into();
        let name_ok = !name.is_empty()
            && name.len() <= MAX_NAME_BYTES
            && !name.bytes().any(|byte| byte <= 0x20 || byte == 0x7f);
        let in_range = |value: u32| (1..=MAX_RATE).contains(&value);
        if !name_ok || !in_range(requests_per_second) || !in_range(burst) {
            return Err(InvalidRateQuota);
        }
        Ok(Self {
            name,
            requests_per_second,
            burst,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn requests_per_second(&self) -> u32 {
        self.requests_per_second
    }

    pub fn burst(&self) -> u32 {
        self.burst
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidRateQuota;

impl fmt::Display for InvalidRateQuota {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(
            "rate quota name must be 1..=128 bytes without whitespace or control characters, and requests_per_second and burst must be in 1..=1000000",
        )
    }
}

impl std::error::Error for InvalidRateQuota {}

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
                app_err_of(&value, StatusCode::TOO_MANY_REQUESTS).with_retry_after(retry_after)
            }
            RateLimitError::Unavailable => app_err_of(&value, StatusCode::SERVICE_UNAVAILABLE),
        }
    }
}

/// `SecurityPlugin` 启动时发布到 `AppState`，handler 用 `ctx.require_state::<RateLimiter>()` 取得。
#[derive(Clone)]
pub struct RateLimiter {
    backend: Arc<Backend>,
    kind: &'static str,
}

enum Backend {
    Process(process::Limiters),
    #[cfg(feature = "redis")]
    Shared(shared::SharedCounter),
}

impl RateLimiter {
    /// 与 HTTP 层选同一个后端：HTTP 层用 Redis 计数时这里也用，否则在进程内计数。
    pub(crate) fn for_stage(
        ctx: &PluginRun,
        stage: &RateStage,
        config: &SecurityConfig,
    ) -> PluginResult<Self> {
        #[cfg(feature = "redis")]
        if let RateStage::Shared(_) = stage {
            let pool = ctx.require_state::<kxed_plugin_redis::RedisPool>()?;
            let counter =
                shared::SharedCounter::new(pool.as_ref().clone(), config.rate_limit.redis_timeout);
            return Ok(Self {
                backend: Arc::new(Backend::Shared(counter)),
                kind: "redis",
            });
        }
        let _ = (ctx, stage, config);
        Ok(Self::process_local())
    }

    /// 进程内计数，供自建 host 或单测在没有 `SecurityPlugin` 时使用。
    pub fn process_local() -> Self {
        Self {
            backend: Arc::new(Backend::Process(process::Limiters::default())),
            kind: "process",
        }
    }

    /// 按 `quota` 为 `key` 扣一次额度；`key` 应取自已认证的主体或服务端确定的值。
    pub async fn check(&self, quota: &RateQuota, key: &str) -> Result<(), RateLimitError> {
        match self.backend.as_ref() {
            Backend::Process(limiters) => limiters.check(quota, key),
            #[cfg(feature = "redis")]
            Backend::Shared(counter) => counter.check(quota, key).await,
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
