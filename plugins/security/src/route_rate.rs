use crate::keyed_counter::{CounterReject, KeyedCounter, MAX_KEYS};
use crate::rate::ClientKey;
use crate::reject::{rate_backend_unavailable, too_many_requests_response};
use crate::{RouteRateLimitConfig, SecurityMetrics, SecurityRejectReason};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use governor::Quota;
use kxed_core::canonical_path;
use kxed_core::plugin::{PluginError, PluginResult};
use std::borrow::Cow;
use std::num::NonZeroU32;
use std::sync::Arc;

struct RouteTier {
    prefix: String,
    counter: KeyedCounter,
    /// 主表满时新来源按所在网段计数：填满主表的一方只能与同网段共用一份额度，其他来源不受影响。
    overflow: KeyedCounter,
}

/// 进程内的按路径前缀分档限流，全局限流先扣；多副本时每档上限按副本数叠加。
pub(crate) struct RouteLimits {
    tiers: Vec<RouteTier>,
    key: ClientKey,
    metrics: SecurityMetrics,
}

impl RouteLimits {
    pub(crate) fn new(
        routes: &[RouteRateLimitConfig],
        key: ClientKey,
        metrics: SecurityMetrics,
    ) -> PluginResult<Option<Arc<Self>>> {
        Self::with_capacity(routes, key, metrics, MAX_KEYS)
    }

    pub(crate) fn with_capacity(
        routes: &[RouteRateLimitConfig],
        key: ClientKey,
        metrics: SecurityMetrics,
        capacity: usize,
    ) -> PluginResult<Option<Arc<Self>>> {
        if routes.is_empty() {
            return Ok(None);
        }
        let tiers = routes
            .iter()
            .map(|route| {
                let quota = Quota::with_period(route.emission())
                    .zip(NonZeroU32::new(route.burst))
                    .map(|(quota, burst)| quota.allow_burst(burst))
                    .ok_or_else(|| {
                        PluginError::message("security route rate limit configuration is invalid")
                    })?;
                Ok(RouteTier {
                    prefix: route.path_prefix.clone(),
                    counter: KeyedCounter::new(quota, capacity),
                    overflow: KeyedCounter::new(quota, capacity),
                })
            })
            .collect::<PluginResult<Vec<_>>>()?;
        Ok(Some(Arc::new(Self {
            tiers,
            key,
            metrics,
        })))
    }

    fn tier(&self, raw_path: &str) -> Option<&RouteTier> {
        longest_tier(&self.tiers, |tier| tier.prefix.as_str(), raw_path)
    }
}

/// 与 auth、authz 一样按解码后的路径匹配：参数路由收到的 `/api/%61dmin` 与 `/api/admin` 扣同一档。
/// 无法唯一解码的路径退回原始路径匹配，扣减不少于不解码时。
pub(crate) fn longest_tier<'a, T>(
    tiers: &'a [T],
    prefix: impl Fn(&T) -> &str,
    raw_path: &str,
) -> Option<&'a T> {
    let path = canonical_path(raw_path).unwrap_or(Cow::Borrowed(raw_path));
    tiers
        .iter()
        .filter(|&tier| covers(prefix(tier), &path))
        .max_by_key(|&tier| prefix(tier).len())
}

/// `/login` 覆盖 `/login` 与 `/login/totp`，不覆盖 `/loginx`；以 `/` 结尾的前缀按目录匹配。
fn covers(prefix: &str, path: &str) -> bool {
    path.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || prefix.ends_with('/') || rest.starts_with('/'))
}

pub(crate) async fn guard(limits: Arc<RouteLimits>, request: Request, next: Next) -> Response {
    if let Some(tier) = limits.tier(request.uri().path()) {
        // 全局 extractor 已对同一请求成功取到 key；这里失败只可能是 header 在两层之间被改写，按全局语义拒绝。
        let Ok(key) = limits.key.exact(&request) else {
            limits.metrics.record(SecurityRejectReason::ForwardedHeader);
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        let verdict = match tier.counter.check(key) {
            Err(CounterReject::Full) => match limits.key.network(&request) {
                Ok(Some(network)) => tier.overflow.check(network),
                _ => Err(CounterReject::Full),
            },
            verdict => verdict,
        };
        match verdict {
            Ok(()) => {}
            Err(CounterReject::Limited(wait)) => {
                limits.metrics.record(SecurityRejectReason::RateLimit);
                return too_many_requests_response(wait.as_secs());
            }
            // 两张表都满时放行新来源会绕过分档额度，与 Redis 不可用时同一原则。
            Err(CounterReject::Full) => return rate_backend_unavailable(&limits.metrics),
        }
    }
    next.run(request).await
}
