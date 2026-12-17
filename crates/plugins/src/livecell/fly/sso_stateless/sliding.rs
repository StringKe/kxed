//! 无状态 SSO Cookie 滑动续期：剩余时间不超过空闲窗口一半时才滚动续签，并严格受绝对上限约束。

use super::{StatelessSsoClaims, StatelessSsoRuntime};
use axum::http::HeaderValue;
use std::time::Duration;

pub(crate) const DEFAULT_STATELESS_IDLE_TTL_SECS: u64 = 7 * 86_400;
pub(crate) const DEFAULT_STATELESS_MAX_LIFETIME_SECS: u64 = 30 * 86_400;

/// 解析生效的无状态 SSO `(idle_ttl, max_lifetime)`；未显式配置时默认空闲 7 天、绝对 30 天。
pub(crate) fn effective_stateless_window(
    legacy_ttl_secs: Option<u64>,
    idle_ttl_secs: Option<u64>,
    max_lifetime_secs: Option<u64>,
) -> (Duration, Duration) {
    if idle_ttl_secs.is_none() && max_lifetime_secs.is_none() {
        if let Some(fixed) = legacy_ttl_secs {
            let d = Duration::from_secs(fixed);
            return (d, d);
        }
    }
    let idle = idle_ttl_secs
        .or(legacy_ttl_secs)
        .unwrap_or(DEFAULT_STATELESS_IDLE_TTL_SECS);
    let max = max_lifetime_secs.unwrap_or_else(|| DEFAULT_STATELESS_MAX_LIFETIME_SECS.max(idle));
    (Duration::from_secs(idle), Duration::from_secs(max))
}

impl StatelessSsoRuntime {
    pub(crate) fn idle_ttl_secs(&self) -> i64 {
        i64::try_from(self.ttl.as_secs()).unwrap_or(i64::MAX)
    }

    pub(crate) fn max_lifetime_secs(&self) -> i64 {
        i64::try_from(self.max_lifetime.as_secs()).unwrap_or(i64::MAX)
    }

    /// 推算票据绝对到期上限；兼容旧版未写 `abs_exp` 的票据，按 `issued_at + max_lifetime` 封顶。
    pub(crate) fn effective_abs_exp(&self, claims: &StatelessSsoClaims) -> i64 {
        claims
            .abs_exp
            .unwrap_or_else(|| claims.issued_at.saturating_add(self.max_lifetime_secs()))
    }

    /// 若票据剩余有效期不超过空闲窗口一半且距绝对上限仍有延长空间，返回续期后的新载荷。
    /// 保持 `issued_at` 与 `abs_exp` 不变，确保 `sso_revoked_before` 水位与绝对上限持续生效。
    pub(crate) fn renewal_claims(
        &self,
        claims: &StatelessSsoClaims,
        now: i64,
    ) -> Option<StatelessSsoClaims> {
        let idle = self.idle_ttl_secs();
        if idle <= 0 {
            return None;
        }
        let abs_exp = self.effective_abs_exp(claims);
        if now >= abs_exp || claims.exp >= abs_exp {
            return None;
        }
        let remaining = claims.exp.saturating_sub(now);
        if remaining.saturating_mul(2) > idle {
            return None;
        }
        let new_exp = now.saturating_add(idle).min(abs_exp);
        if new_exp <= claims.exp {
            return None;
        }
        let mut renewed = claims.clone();
        renewed.exp = new_exp;
        renewed.abs_exp = Some(abs_exp);
        renewed.renewed_at = Some(now);
        Some(renewed)
    }

    /// 对已通过验签与吊销校验的票据按半程阈值生成续期 `Set-Cookie` 并同步刷新进程内缓存。
    pub(crate) fn renew_cookie_header_for(
        &self,
        claims: &StatelessSsoClaims,
        now: i64,
    ) -> Option<HeaderValue> {
        let renewed = self.renewal_claims(claims, now)?;
        let header = self.set_cookie_header(&renewed)?;
        self.remember(&renewed, now);
        Some(header)
    }
}
