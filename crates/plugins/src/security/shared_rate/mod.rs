//! 基于 Redis 的跨进程共享 HTTP 限流计数：单次 Lua 脚本同时核验全局档与命中的最长路径前缀档，
//! 后端不可用时按 `on_backend_failure`（默认 `local`）降级到本机同额度限流或返回 503，连续失败后短路并单飞定时试探恢复。

mod fallback;
#[cfg(test)]
mod fallback_tests;

use self::fallback::{
    BackendAttempt, BackendCircuit, DEFAULT_FAILURE_THRESHOLD, DEFAULT_PROBE_INTERVAL,
    LocalFallback,
};
use crate::redis::RedisPool;
use crate::redis::escape_hash_tag;
use crate::redis::script::LuaScript;
use crate::security::rate::{Client, ClientKey};
use crate::security::rate_limiter::emission_micros;
use crate::security::reject::{
    forwarded_header_unavailable, rate_backend_unavailable, too_many_requests_response,
};
use crate::security::route_rate::keyed_counter::CounterReject;
use crate::security::route_rate::longest_tier;
use crate::security::trace;
use crate::security::{
    RateLimitConfig, RateLimitFailurePolicy, SecurityMetrics, SecurityRejectReason,
};
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use fred::error::Error;
use kxed_core::debug_trace::TraceSeverity;
use std::sync::Arc;
use std::time::Duration;

static GCRA_SCRIPT: LuaScript = LuaScript::from_source(include_str!("gcra.lua"));
const RATE_KEY_SEGMENT: &str = "security:rate:";
const GLOBAL_SCOPE: &str = "*";

/// 按 `AppConfig::redis_prefix` 派生共享限流键前缀；未配置 `app.slug`/`app.name` 时保持 `kxed:security:rate:`。
pub(crate) fn rate_key_prefix(app: &kxed_core::crypto::AppConfig) -> String {
    app.redis_prefix(RATE_KEY_SEGMENT)
}

fn rate_key(prefix: &str, client: &str, scope: &str) -> String {
    let escaped_prefix = escape_hash_tag(prefix);
    let tag = if client.is_empty() {
        "unknown".to_owned()
    } else {
        escape_hash_tag(client)
    };
    format!("{escaped_prefix}{{{tag}}}:{scope}")
}

struct Tier {
    scope: String,
    emission_micros: u64,
    burst: u32,
    on_backend_failure: Option<RateLimitFailurePolicy>,
}

impl Tier {
    fn new(
        scope: &str,
        emission: Duration,
        burst: u32,
        on_backend_failure: Option<RateLimitFailurePolicy>,
    ) -> Self {
        Self {
            scope: scope.to_owned(),
            emission_micros: emission_micros(emission),
            burst,
            on_backend_failure,
        }
    }
}

pub(crate) struct SharedLimits {
    pool: RedisPool,
    key_prefix: String,
    global: Tier,
    routes: Vec<Tier>,
    key: ClientKey,
    metrics: SecurityMetrics,
    timeout: Duration,
    default_failure_policy: RateLimitFailurePolicy,
    circuit: BackendCircuit,
    local_fallback: LocalFallback,
}

impl SharedLimits {
    pub(crate) fn new(
        pool: RedisPool,
        key_prefix: String,
        config: &RateLimitConfig,
        key: ClientKey,
        metrics: SecurityMetrics,
    ) -> Arc<Self> {
        Self::with_circuit(
            pool,
            key_prefix,
            config,
            key,
            metrics,
            DEFAULT_FAILURE_THRESHOLD,
            DEFAULT_PROBE_INTERVAL,
        )
    }

    pub(crate) fn with_circuit(
        pool: RedisPool,
        key_prefix: String,
        config: &RateLimitConfig,
        key: ClientKey,
        metrics: SecurityMetrics,
        failure_threshold: u32,
        probe_interval: Duration,
    ) -> Arc<Self> {
        let routes = config
            .routes
            .iter()
            .map(|route| {
                Tier::new(
                    &route.path_prefix,
                    route.emission(),
                    route.burst,
                    route.on_backend_failure,
                )
            })
            .collect();
        Arc::new(Self {
            pool,
            key_prefix,
            global: Tier::new(GLOBAL_SCOPE, config.emission(), config.burst, None),
            routes,
            key,
            metrics,
            timeout: config.backend_timeout,
            default_failure_policy: config.on_backend_failure,
            circuit: BackendCircuit::new(failure_threshold, probe_interval),
            local_fallback: LocalFallback::new(config),
        })
    }

    fn matched_route_index(&self, raw_path: &str) -> Option<usize> {
        let matched = longest_tier(&self.routes, |tier| tier.scope.as_str(), raw_path)?;
        let base = self.routes.as_ptr() as usize;
        let ptr = (matched as *const Tier) as usize;
        Some((ptr - base) / std::mem::size_of::<Tier>())
    }

    fn failure_policy(&self, matched_route_idx: Option<usize>) -> RateLimitFailurePolicy {
        matched_route_idx
            .and_then(|idx| self.routes.get(idx))
            .and_then(|tier| tier.on_backend_failure)
            .unwrap_or(self.default_failure_policy)
    }

    /// 以来源标签作为 Redis Cluster hash tag，确保同一请求的全局档与分档落在同一槽位原子判定。
    async fn check(&self, client: &str, matched_route_idx: Option<usize>) -> Result<u64, Error> {
        let mut keys = Vec::with_capacity(2);
        let mut args = Vec::with_capacity(4);
        let route_tier = matched_route_idx.and_then(|idx| self.routes.get(idx));
        for tier in std::iter::once(&self.global).chain(route_tier) {
            keys.push(rate_key(&self.key_prefix, client, &tier.scope));
            args.push(tier.emission_micros.to_string());
            args.push(tier.burst.to_string());
        }
        let connection = self.pool.next_connected();
        GCRA_SCRIPT.eval(connection, keys, args).await
    }
}

pub(crate) async fn guard(limits: Arc<SharedLimits>, request: Request, next: Next) -> Response {
    let Ok(client) = limits.key.client(&request) else {
        return forwarded_header_unavailable(&limits.metrics);
    };
    let client_label = shared_label(client);
    let matched_idx = limits.matched_route_index(request.uri().path());
    let policy = limits.failure_policy(matched_idx);

    let attempt = limits.circuit.begin_attempt();
    if matches!(attempt, BackendAttempt::SkipDegraded) {
        return apply_failure_policy(&limits, policy, matched_idx, request, next).await;
    }
    let checked = tokio::time::timeout(limits.timeout, limits.check(&client_label, matched_idx));
    let outcome = checked.await;
    drop(attempt);
    match outcome {
        Ok(Ok(0)) => {
            limits.circuit.record_success();
            next.run(request).await
        }
        Ok(Ok(wait_micros)) => {
            limits.circuit.record_success();
            limits.metrics.record(SecurityRejectReason::RateLimit);
            too_many_requests_response(wait_micros / 1_000_000)
        }
        Ok(Err(error)) => {
            tracing::debug!(
                kind = error.kind().to_str(),
                "shared rate limit check failed"
            );
            limits.circuit.record_failure(error.kind().to_str(), policy);
            apply_failure_policy(&limits, policy, matched_idx, request, next).await
        }
        Err(_) => {
            limits.circuit.record_failure("timeout", policy);
            apply_failure_policy(&limits, policy, matched_idx, request, next).await
        }
    }
}

async fn apply_failure_policy(
    limits: &SharedLimits,
    policy: RateLimitFailurePolicy,
    matched_idx: Option<usize>,
    request: Request,
    next: Next,
) -> Response {
    match policy {
        RateLimitFailurePolicy::Reject => rate_backend_unavailable(&limits.metrics),
        RateLimitFailurePolicy::Local => {
            limits.metrics.record_rate_backend_fallback();
            trace::record_decision(
                "rate_limit",
                "FallbackLocal",
                "rate_backend_fallback",
                || "redis rate limit unavailable; fell back to process-local limiter".to_owned(),
                TraceSeverity::Warn,
            );
            match limits
                .local_fallback
                .check(&limits.key, &request, matched_idx)
            {
                Ok(()) => next.run(request).await,
                Err(CounterReject::Limited(wait)) => {
                    limits.metrics.record(SecurityRejectReason::RateLimit);
                    too_many_requests_response(wait.as_secs())
                }
                Err(CounterReject::Full) => rate_backend_unavailable(&limits.metrics),
            }
        }
    }
}

/// 将自定义限流键映射为定长 BLAKE3 摘要并加 `key:` 前缀，保证跨进程确定性且不与 IP 文本冲突。
fn shared_label(client: Client) -> String {
    match client {
        Client::Custom(key) => {
            let digest = blake3::hash(key.as_bytes()).to_hex();
            format!("key:{}", &digest[..16])
        }
        Client::Address(address) => {
            address.map_or_else(|| "unknown".to_owned(), |address| address.to_string())
        }
    }
}
