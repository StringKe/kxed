pub(crate) mod keyed_counter;

use self::keyed_counter::{CounterReject, KeyedCounter, MAX_KEYS};
use crate::security::guards::Guard;
use crate::security::rate::ClientKey;
use crate::security::reject::{rate_backend_unavailable, too_many_requests_response};
use crate::security::{RouteRateLimitConfig, SecurityMetrics, SecurityRejectReason};
use axum::extract::Request;
use axum::http::StatusCode;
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
    /// 主表满载时按所属网段（IPv4 `/24`、IPv6 `/48`）共享溢出配额，隔离刷表来源对其他网段的影响。
    overflow: KeyedCounter,
}

/// 进程内按最长路径前缀匹配的分档限流器，位于全局限流内侧。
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

/// 按百分号解码规范化后的路径匹配最长前缀档位；无法唯一规范化时回退原始路径匹配。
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

fn covers(prefix: &str, path: &str) -> bool {
    path.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || prefix.ends_with('/') || rest.starts_with('/'))
}

pub(crate) struct RouteRate(pub(crate) Arc<RouteLimits>);

impl Guard for RouteRate {
    type Ctx = ();

    fn enter(&self, request: &mut Request) -> Result<(), Box<Response>> {
        let limits = &self.0;
        let request = &*request;
        let Some(tier) = limits.tier(request.uri().path()) else {
            return Ok(());
        };
        let Ok(key) = limits.key.exact(request) else {
            limits.metrics.record(SecurityRejectReason::ForwardedHeader);
            return Err(Box::new(StatusCode::SERVICE_UNAVAILABLE.into_response()));
        };
        let verdict = match tier.counter.check(key) {
            Err(CounterReject::Full) => match limits.key.network(request) {
                Ok(Some(network)) => tier.overflow.check(network),
                _ => Err(CounterReject::Full),
            },
            verdict => verdict,
        };
        match verdict {
            Ok(()) => Ok(()),
            Err(CounterReject::Limited(wait)) => {
                limits.metrics.record(SecurityRejectReason::RateLimit);
                Err(Box::new(too_many_requests_response(wait.as_secs())))
            }
            Err(CounterReject::Full) => Err(Box::new(rate_backend_unavailable(&limits.metrics))),
        }
    }
}
