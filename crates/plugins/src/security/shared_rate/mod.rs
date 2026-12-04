//! 基于 Redis 的跨进程共享 HTTP 限流计数：单次 Lua 脚本同时核验全局档与命中的最长路径前缀档。

use crate::redis::RedisPool;
use crate::security::rate::{Client, ClientKey};
use crate::security::rate_limiter::emission_micros;
use crate::security::reject::{rate_backend_unavailable, too_many_requests_response};
use crate::security::route_rate::longest_tier;
use crate::security::{RateLimitConfig, SecurityMetrics, SecurityRejectReason};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use fred::error::Error;
use fred::interfaces::LuaInterface;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::OnceCell;

const SCRIPT: &str = include_str!("gcra.lua");
const RATE_KEY_SEGMENT: &str = "security:rate:";
const GLOBAL_SCOPE: &str = "*";

/// 按 `AppConfig::redis_prefix` 派生共享限流键前缀；未配置 `app.slug`/`app.name` 时保持 `kxed:security:rate:`。
pub(crate) fn rate_key_prefix(app: &kxed_core::crypto::AppConfig) -> String {
    app.redis_prefix(RATE_KEY_SEGMENT)
}

fn rate_key(prefix: &str, client: &str, scope: &str) -> String {
    format!("{prefix}{{{client}}}:{scope}")
}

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

pub(crate) struct SharedLimits {
    pool: RedisPool,
    script: OnceCell<String>,
    key_prefix: String,
    global: Tier,
    routes: Vec<Tier>,
    key: ClientKey,
    metrics: SecurityMetrics,
    timeout: Duration,
}

impl SharedLimits {
    pub(crate) fn new(
        pool: RedisPool,
        key_prefix: String,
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
            key_prefix,
            global: Tier::new(GLOBAL_SCOPE, config.emission(), config.burst),
            routes,
            key,
            metrics,
            timeout: config.backend_timeout,
        })
    }

    fn tier(&self, raw_path: &str) -> Option<&Tier> {
        longest_tier(&self.routes, |tier| tier.scope.as_str(), raw_path)
    }

    /// 以来源标签作为 Redis Cluster hash tag，确保同一请求的全局档与分档落在同一槽位原子判定。
    async fn check(&self, client: &str, path: &str) -> Result<u64, Error> {
        let mut keys = Vec::with_capacity(2);
        let mut args = Vec::with_capacity(4);
        for tier in std::iter::once(&self.global).chain(self.tier(path)) {
            keys.push(rate_key(&self.key_prefix, client, &tier.scope));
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
            Err(error) if error.details().starts_with("NOSCRIPT") => {
                connection.eval(SCRIPT, keys, args).await
            }
            result => result,
        }
    }
}

pub(crate) async fn guard(limits: Arc<SharedLimits>, request: Request, next: Next) -> Response {
    let Ok(client) = limits.key.client(&request) else {
        limits.metrics.record(SecurityRejectReason::ForwardedHeader);
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let client = shared_label(client);
    let checked = tokio::time::timeout(limits.timeout, limits.check(&client, request.uri().path()));
    match checked.await {
        Ok(Ok(0)) => next.run(request).await,
        Ok(Ok(wait_micros)) => {
            limits.metrics.record(SecurityRejectReason::RateLimit);
            too_many_requests_response(wait_micros / 1_000_000)
        }
        Ok(Err(error)) => {
            tracing::debug!(
                kind = error.kind().to_str(),
                "shared rate limit check failed"
            );
            rate_backend_unavailable(&limits.metrics)
        }
        Err(_) => rate_backend_unavailable(&limits.metrics),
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

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::crypto::AppConfig;
    use kxed_core::ConfigLoader;

    fn load_app(slug: Option<&str>) -> Arc<AppConfig> {
        let mut loader = ConfigLoader::testing();
        if let Some(slug) = slug {
            loader = loader.with_override("app.slug", slug).unwrap();
        }
        loader.load().unwrap().config::<AppConfig>().unwrap()
    }

    #[test]
    fn rate_key_prefix_defaults_without_slug_and_isolates_by_app_slug() {
        let default_prefix = rate_key_prefix(&load_app(None));
        assert_eq!(default_prefix, "kxed:security:rate:");
        assert_eq!(
            rate_key(&default_prefix, "127.0.0.1", GLOBAL_SCOPE),
            "kxed:security:rate:{127.0.0.1}:*"
        );

        let alpha_prefix = rate_key_prefix(&load_app(Some("alpha_app")));
        let beta_prefix = rate_key_prefix(&load_app(Some("beta_app")));
        assert_eq!(alpha_prefix, "alpha_app:security:rate:");
        assert_eq!(beta_prefix, "beta_app:security:rate:");
        assert_ne!(
            rate_key(&alpha_prefix, "127.0.0.1", GLOBAL_SCOPE),
            rate_key(&beta_prefix, "127.0.0.1", GLOBAL_SCOPE)
        );
    }
}
