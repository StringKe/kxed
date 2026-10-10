//! 集群共享的限流计数：全局一档与按路径前缀的分档都存在 Redis，所有进程扣同一个计数。

use crate::rate::{Client, ClientKey};
use crate::reject::too_many_requests_response;
use crate::route_rate::longest_tier;
use crate::{RateLimitConfig, SecurityMetrics, SecurityReject};
use axum::extract::Request;
use axum::http::header::RETRY_AFTER;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use fred::error::Error;
use fred::interfaces::LuaInterface;
use kxed_plugin_redis::RedisPool;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::OnceCell;

const SCRIPT: &str = include_str!("gcra.lua");
const KEY_PREFIX: &str = "kxed:security:rate:";
const GLOBAL_SCOPE: &str = "*";

struct Tier {
    scope: String,
    emission_micros: u64,
    burst: u32,
}

impl Tier {
    fn new(scope: &str, emission: Duration, burst: u32) -> Self {
        Self {
            scope: scope.to_owned(),
            emission_micros: emission_micros(emission),
            burst,
        }
    }
}

/// Lua 脚本按微秒计时；向上取整保证不比进程内后端多放行。
pub(crate) fn emission_micros(emission: Duration) -> u64 {
    let micros = emission.as_nanos().div_ceil(1_000);
    u64::try_from(micros).unwrap_or(u64::MAX)
}

pub(crate) struct SharedLimits {
    pool: RedisPool,
    script: OnceCell<String>,
    global: Tier,
    routes: Vec<Tier>,
    key: ClientKey,
    metrics: SecurityMetrics,
    timeout: Duration,
}

impl SharedLimits {
    pub(crate) fn new(
        pool: RedisPool,
        config: &RateLimitConfig,
        key: ClientKey,
        metrics: SecurityMetrics,
    ) -> Arc<Self> {
        let routes = config
            .routes
            .iter()
            .map(|route| Tier::new(&route.path_prefix, route.emission(), route.burst))
            .collect();
        Arc::new(Self {
            pool,
            script: OnceCell::new(),
            global: Tier::new(GLOBAL_SCOPE, config.emission(), config.burst),
            routes,
            key,
            metrics,
            timeout: config.redis_timeout,
        })
    }

    fn tier(&self, raw_path: &str) -> Option<&Tier> {
        longest_tier(&self.routes, |tier| tier.scope.as_str(), raw_path)
    }

    /// 返回 0 表示放行，否则是需要等待的微秒数。来源 key 作 hash tag，Redis Cluster 下同一请求的各档落在同一个 slot。
    async fn check(&self, client: &str, path: &str) -> Result<u64, Error> {
        let mut keys = Vec::with_capacity(2);
        let mut args = Vec::with_capacity(4);
        for tier in std::iter::once(&self.global).chain(self.tier(path)) {
            keys.push(format!("{KEY_PREFIX}{{{client}}}:{}", tier.scope));
            args.push(tier.emission_micros.to_string());
            args.push(tier.burst.to_string());
        }
        let connection = self.pool.next_connected();
        let hash = self
            .script
            .get_or_try_init(|| connection.script_load::<String, _>(SCRIPT))
            .await?;
        match connection
            .evalsha(hash.clone(), keys.clone(), args.clone())
            .await
        {
            // NOSCRIPT 说明脚本没有执行，重新加载后重发不会重复扣减。
            Err(error) if error.details().starts_with("NOSCRIPT") => {
                connection.script_load::<String, _>(SCRIPT).await?;
                connection.evalsha(hash.clone(), keys, args).await
            }
            result => result,
        }
    }
}

pub(crate) async fn guard(limits: Arc<SharedLimits>, request: Request, next: Next) -> Response {
    let Ok(client) = limits.key.client(&request) else {
        limits.metrics.record(SecurityReject::ForwardedHeader);
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let client = shared_label(client);
    let checked = tokio::time::timeout(limits.timeout, limits.check(&client, request.uri().path()));
    match checked.await {
        Ok(Ok(0)) => next.run(request).await,
        Ok(Ok(wait_micros)) => {
            limits.metrics.record(SecurityReject::RateLimit);
            too_many_requests_response(wait_micros / 1_000_000)
        }
        Ok(Err(error)) => {
            tracing::debug!(
                kind = error.kind().to_str(),
                "shared rate limit check failed"
            );
            backend_unavailable(&limits.metrics)
        }
        Err(_) => backend_unavailable(&limits.metrics),
    }
}

/// 应用 key 换成定长摘要：长度不受 header 影响；BLAKE3 跨 Rust 版本稳定，滚动升级时新旧 binary 扣同一个计数，
/// `key:` 前缀让它不与 IP 文本相撞。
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

/// 共享计数不可用时拒绝而不是放行：放行会让每个进程各自无限额，与 forwarded header 失效时的 503 同一原则。
fn backend_unavailable(metrics: &SecurityMetrics) -> Response {
    metrics.record(SecurityReject::RateBackend);
    (StatusCode::SERVICE_UNAVAILABLE, [(RETRY_AFTER, "1")]).into_response()
}
