use crate::rate::ClientKey;
use crate::reject::too_many_requests_response;
use crate::{RouteRateLimitConfig, SecurityMetrics, SecurityReject};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use governor::clock::Clock;
use governor::{DefaultKeyedRateLimiter, Quota, RateLimiter};
use kxed_core::canonical_path;
use kxed_core::plugin::{PluginError, PluginResult};
use std::borrow::Cow;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;
use tower_governor::key_extractor::KeyExtractor;

struct RouteTier {
    prefix: String,
    limiter: DefaultKeyedRateLimiter<u32>,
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
        if routes.is_empty() {
            return Ok(None);
        }
        let tiers = routes
            .iter()
            .map(|route| {
                let rate = u64::from(route.requests_per_second);
                let period = Duration::from_nanos(1_000_000_000_u64.div_ceil(rate));
                let quota = Quota::with_period(period)
                    .zip(NonZeroU32::new(route.burst))
                    .map(|(quota, burst)| quota.allow_burst(burst))
                    .ok_or_else(|| {
                        PluginError::message("security route rate limit configuration is invalid")
                    })?;
                Ok(RouteTier {
                    prefix: route.path_prefix.clone(),
                    limiter: RateLimiter::keyed(quota),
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
        let Ok(key) = limits.key.extract(&request) else {
            limits.metrics.record(SecurityReject::ForwardedHeader);
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        if let Err(not_until) = tier.limiter.check_key(&key) {
            let wait = not_until.wait_time_from(tier.limiter.clock().now());
            limits.metrics.record(SecurityReject::RateLimit);
            return too_many_requests_response(wait.as_secs());
        }
    }
    next.run(request).await
}
