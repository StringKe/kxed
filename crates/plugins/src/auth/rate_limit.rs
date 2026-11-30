//! 身份无关的三维防撞库认证限流器：按来源、同源+标识、标识全局三个维度约束任意业务域（如手机号 OTP、邮箱登录、资金密码）的尝试频次；
//! 标识全局维度满额后不锁死真实用户，而是为每个新来源每窗口放行一次。

use crate::security::{RateLimitError, RateLimiter, RateQuota};
use kxed_core::{AppErr, StatusCode};
use std::net::IpAddr;
use std::time::Duration;

/// 同一来源跨全部标识的默认准入配额：60 秒内 20 次，查库前原子扣减，成功时退回本次占用。
pub const AUTH_SOURCE_QUOTA: RateQuota =
    RateQuota::per("auth-login-source", 20, Duration::from_secs(60), 20);

/// 同一来源对同一标识的默认失败配额：60 秒内 5 次，满额返回 429 `rate_limited`，认证成功清零。
pub const AUTH_IDENTIFIER_SOURCE_QUOTA: RateQuota =
    RateQuota::per("auth-login", 5, Duration::from_secs(60), 5);

/// 全部来源对同一标识的默认汇总配额：300 秒内 50 次；触顶后每个来源每 300 秒仍放行一次并计入饱和指标。
pub const AUTH_IDENTIFIER_QUOTA: RateQuota =
    RateQuota::per("auth-login-account", 50, Duration::from_secs(300), 50);

const UNKNOWN_IDENTIFIER_QUOTA: RateQuota =
    RateQuota::per("auth-login-unknown", 5, Duration::from_secs(60), 5);
const SATURATED_PASS_QUOTA: RateQuota =
    RateQuota::per("auth-login-saturated", 1, Duration::from_secs(300), 1);
const MAX_SCOPE_BYTES: usize = 64;

/// [`AuthRateLimiter`] 使用的五组限流配额，可通过 `with_*` 按业务域覆写默认值。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthRateQuotas {
    source: RateQuota,
    identifier_from_source: RateQuota,
    identifier: RateQuota,
    unknown_identifier: RateQuota,
    saturated_pass: RateQuota,
}

impl Default for AuthRateQuotas {
    fn default() -> Self {
        Self {
            source: AUTH_SOURCE_QUOTA,
            identifier_from_source: AUTH_IDENTIFIER_SOURCE_QUOTA,
            identifier: AUTH_IDENTIFIER_QUOTA,
            unknown_identifier: UNKNOWN_IDENTIFIER_QUOTA,
            saturated_pass: SATURATED_PASS_QUOTA,
        }
    }
}

impl AuthRateQuotas {
    /// 创建包含默认防撞库配额的参数集。
    pub fn new() -> Self {
        Self::default()
    }

    /// 覆写同一来源跨全部标识的准入配额。
    #[must_use]
    pub fn with_source(mut self, quota: RateQuota) -> Self {
        self.source = quota;
        self
    }

    /// 覆写同一来源对同一标识的失败配额。
    #[must_use]
    pub fn with_identifier_from_source(mut self, quota: RateQuota) -> Self {
        self.identifier_from_source = quota;
        self
    }

    /// 覆写全部来源对同一标识的汇总配额。
    #[must_use]
    pub fn with_identifier(mut self, quota: RateQuota) -> Self {
        self.identifier = quota;
        self
    }

    /// 覆写同一来源对未知标识的共用配额。
    #[must_use]
    pub fn with_unknown_identifier(mut self, quota: RateQuota) -> Self {
        self.unknown_identifier = quota;
        self
    }

    /// 覆写标识全局配额触顶后，每个来源每窗口获得的单次放行配额。
    #[must_use]
    pub fn with_saturated_pass(mut self, quota: RateQuota) -> Self {
        self.saturated_pass = quota;
        self
    }

    /// 读取来源维配额。
    pub fn source(&self) -> &RateQuota {
        &self.source
    }

    /// 读取同源+标识维配额。
    pub fn identifier_from_source(&self) -> &RateQuota {
        &self.identifier_from_source
    }

    /// 读取标识全局维配额。
    pub fn identifier(&self) -> &RateQuota {
        &self.identifier
    }

    /// 读取未知标识维配额。
    pub fn unknown_identifier(&self) -> &RateQuota {
        &self.unknown_identifier
    }

    /// 读取全局配额触顶后的新来源单次放行配额。
    pub fn saturated_pass(&self) -> &RateQuota {
        &self.saturated_pass
    }
}

/// 通用认证防撞库限流器，由 `ctx.auth_rate_limiter()?` 获取（注册 `SecurityPlugin` 时自动复用其进程内或 Redis 后端）。
/// 限流键以 `|` 分隔（`scope` 与规整后的来源 IP 均不含 `|`，业务标识置于末尾，任意手机号、邮箱或外部 ID 均不碰撞）。
#[derive(Clone, Debug)]
pub struct AuthRateLimiter {
    limiter: RateLimiter,
    quotas: AuthRateQuotas,
}

impl AuthRateLimiter {
    /// 基于给定底层 [`RateLimiter`] 构造默认配额的防撞库限流器。
    pub fn new(limiter: RateLimiter) -> Self {
        Self {
            limiter,
            quotas: AuthRateQuotas::default(),
        }
    }

    /// 使用自定义 [`AuthRateQuotas`] 覆写默认配额。
    #[must_use]
    pub fn with_quotas(mut self, quotas: AuthRateQuotas) -> Self {
        self.quotas = quotas;
        self
    }

    /// 读取当前生效的配额集。
    pub fn quotas(&self) -> &AuthRateQuotas {
        &self.quotas
    }

    /// 原子执行三维准入检查并扣减额度（来源 -> 同源+标识 -> 标识全局含触顶单来源放行）；认证成功时调用 [`Self::clear_identifier`] 退回来源并清零失败计数。
    pub async fn check_attempt(
        &self,
        scope: &str,
        identifier: &str,
        source: Option<IpAddr>,
    ) -> Result<(), AppErr> {
        self.admit_source(scope, source).await?;
        self.admit_identifier(scope, identifier, source).await
    }

    /// 在查库或发送验证码之前原子占用一次来源维配额，防止并发枚举打穿后端存储。
    pub async fn admit_source(&self, scope: &str, source: Option<IpAddr>) -> Result<(), AppErr> {
        validate_scope(scope)?;
        let key = source_key(scope, source);
        self.limiter.check(&self.quotas.source, &key).await?;
        Ok(())
    }

    /// 在已知业务标识后校验同源+标识与标识全局两个维度；全局触顶时每个来源每窗口仍放行一次。
    pub async fn admit_identifier(
        &self,
        scope: &str,
        identifier: &str,
        source: Option<IpAddr>,
    ) -> Result<(), AppErr> {
        self.admit_identifier_from_source(scope, identifier, source)
            .await?;
        self.admit_account(scope, identifier, source).await
    }

    /// 对不存在的标识扣减该来源共用的未知标识配额，避免随机枚举撑大计数表。
    pub async fn admit_unknown(&self, scope: &str, source: Option<IpAddr>) -> Result<(), AppErr> {
        validate_scope(scope)?;
        let key = source_key(scope, source);
        self.limiter
            .check(&self.quotas.unknown_identifier, &key)
            .await?;
        Ok(())
    }

    /// 在未前置调用 [`Self::check_attempt`] 的场景下记录一次认证失败（扣减同源+标识与标识全局维度，勿与 `check_attempt` 对同一次尝试重复调用）。
    pub async fn record_failure(
        &self,
        scope: &str,
        identifier: &str,
        source: Option<IpAddr>,
    ) -> Result<(), AppErr> {
        self.admit_identifier(scope, identifier, source).await
    }

    /// 认证通过后原子退回本次占用的来源配额，并清零该标识在同源与全局两个维度的失败计数。
    pub async fn clear_identifier(&self, scope: &str, identifier: &str, source: Option<IpAddr>) {
        self.clear_account(scope, identifier, identifier, source)
            .await;
    }

    pub(crate) async fn admit_identifier_from_source(
        &self,
        scope: &str,
        identifier: &str,
        source: Option<IpAddr>,
    ) -> Result<(), AppErr> {
        validate_scope(scope)?;
        validate_identifier(identifier)?;
        let key = format!("{}|{identifier}", source_key(scope, source));
        self.limiter
            .check(&self.quotas.identifier_from_source, &key)
            .await?;
        Ok(())
    }

    pub(crate) async fn admit_account(
        &self,
        scope: &str,
        account: &str,
        source: Option<IpAddr>,
    ) -> Result<(), AppErr> {
        validate_scope(scope)?;
        validate_identifier(account)?;
        let key = format!("{scope}|{account}");
        match self.limiter.check(&self.quotas.identifier, &key).await {
            Err(RateLimitError::Limited { .. }) => {
                saturated(&key, self.quotas.identifier.burst());
                let pass = format!("{}|{account}", source_key(scope, source));
                self.limiter
                    .check(&self.quotas.saturated_pass, &pass)
                    .await?;
                Ok(())
            }
            other => other.map_err(AppErr::from),
        }
    }

    pub(crate) async fn clear_account(
        &self,
        scope: &str,
        identifier: &str,
        account: &str,
        source: Option<IpAddr>,
    ) {
        if validate_scope(scope).is_err()
            || validate_identifier(identifier).is_err()
            || validate_identifier(account).is_err()
        {
            return;
        }
        let source = source_key(scope, source);
        if let Err(error) = self.limiter.refund(&self.quotas.source, &source, 1).await {
            tracing::debug!(%error, "login source attempt was not refunded");
        }
        let by_source = format!("{source}|{identifier}");
        let by_account = format!("{scope}|{account}");
        for (quota, key) in [
            (&self.quotas.identifier_from_source, by_source.as_str()),
            (&self.quotas.identifier, by_account.as_str()),
        ] {
            if let Err(error) = self.limiter.clear(quota, key).await {
                tracing::warn!(%error, "login failure count was not cleared");
            }
        }
    }
}

/// IPv4 取原地址、IPv6 取 /64 前缀；无 HTTP 请求上下文（任务、命令）共用 `"unknown"`。
fn source_label(source: Option<IpAddr>) -> String {
    source.map_or_else(
        || "unknown".to_owned(),
        |ip| kxed_core::source_prefix(ip).to_string(),
    )
}

fn source_key(scope: &str, source: Option<IpAddr>) -> String {
    format!("{scope}|{}", source_label(source))
}

fn validate_scope(scope: &str) -> Result<(), AppErr> {
    if !scope.is_empty()
        && scope.len() <= MAX_SCOPE_BYTES
        && scope
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-'))
    {
        return Ok(());
    }
    Err(AppErr::new(
        StatusCode::BAD_REQUEST,
        "auth rate limit scope must be 1..=64 ASCII bytes matching [a-z0-9_.-]",
    )
    .with_code("auth_invalid_scope"))
}

fn validate_identifier(identifier: &str) -> Result<(), AppErr> {
    if !identifier.is_empty() {
        return Ok(());
    }
    Err(AppErr::new(
        StatusCode::BAD_REQUEST,
        "auth rate limit identifier must not be empty",
    )
    .with_code("auth_invalid_identifier"))
}

fn saturated(bucket: &str, limit: u32) {
    if let Some(suppressed) = crate::auth::metrics::saturation::account_hit() {
        tracing::warn!(
            bucket,
            limit,
            suppressed,
            "account-wide login failures reached the limit; each source is admitted once per window"
        );
    }
}
