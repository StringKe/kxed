use crate::layer::{build_transform, RateStage};
use crate::rate::{ClientKey, RateKeyFn};
use crate::{RateLimitBackendKind, SecurityConfig, SecurityMetrics};
use axum::http::HeaderMap;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
};
use kxed_core::{ProcessLocalSurface, ProcessTopology};
use std::fmt;
use std::sync::Arc;

pub struct SecurityCapability;

impl PluginCapability for SecurityCapability {}

/// 限流计数后端由 `security.rate_limit.backend` 决定：`auto`（默认）在 `RedisPlugin` 提供连接池时集群内所有进程共用
/// 一个计数，否则在进程内计数，N 个进程的整体上限是配置值的 N 倍；启动时已在集群中的进程须在
/// `fabric.allow_process_local` 列出 `rate_limit` 承认这一点，否则 start 失败。
#[derive(Clone, Default)]
pub struct SecurityPlugin {
    rate_key: Option<Arc<RateKeyFn>>,
}

impl SecurityPlugin {
    pub const fn new() -> Self {
        Self { rate_key: None }
    }

    /// 全局与分档限流改按 `key` 返回的值计数，返回 `None` 的请求仍按来源地址计数。
    /// Security 在认证之前运行：key 要取自本层能确认的值（入口网关写入的主体、验过签名的 token），
    /// 客户端可随意改写的 header 每换一个值就得到一份新额度。
    pub fn rate_limit_key<F>(mut self, key: F) -> Self
    where
        F: Fn(&HeaderMap) -> Option<String> + Send + Sync + 'static,
    {
        self.rate_key = Some(Arc::new(key));
        self
    }
}

impl fmt::Debug for SecurityPlugin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SecurityPlugin")
            .field("rate_limit_key", &self.rate_key.is_some())
            .finish()
    }
}

#[cfg_attr(not(feature = "redis"), allow(unused_variables))]
fn rate_stage(
    ctx: &PluginRun,
    config: &SecurityConfig,
    key: ClientKey,
    metrics: SecurityMetrics,
) -> PluginResult<RateStage> {
    #[cfg(feature = "redis")]
    if let Some(pool) = shared_pool(ctx, config.rate_limit.backend)? {
        let limits = crate::shared_rate::SharedLimits::new(pool, &config.rate_limit, key, metrics);
        return Ok(RateStage::Shared(limits));
    }
    #[cfg(not(feature = "redis"))]
    if config.rate_limit.backend == RateLimitBackendKind::Redis {
        return Err(PluginError::message(
            "security.rate_limit.backend = \"redis\" requires the kxed feature `security-redis` (kxed-plugin-security feature `redis`)",
        ));
    }
    let topology = ctx.require_state::<ProcessTopology>()?;
    if !topology.allows_process_local(ProcessLocalSurface::RateLimit) {
        return Err(PluginError::message(
            "security rate limits are counted per process but this process is clustered; register RedisPlugin with redis.url (facade feature security-redis) so security.rate_limit.backend = \"auto\" shares one counter, or set fabric.allow_process_local = [\"rate_limit\"]",
        ));
    }
    // seeds 为空、运行期才被加入集群的进程已经在服务，不能再失败，只能告警。
    topology.when_clustered(move || {
        metrics.mark_process_local_clustered();
        warn_process_local();
    });
    Ok(RateStage::Process(key))
}

/// `auto` 有连接池就用，`redis` 缺连接池时失败，`memory` 不看连接池。
#[cfg(feature = "redis")]
fn shared_pool(
    ctx: &PluginRun,
    kind: RateLimitBackendKind,
) -> PluginResult<Option<kxed_plugin_redis::RedisPool>> {
    if kind == RateLimitBackendKind::Memory {
        return Ok(None);
    }
    let pool = ctx.app_state().get::<kxed_plugin_redis::RedisPool>();
    match pool {
        Some(pool) => Ok(Some(pool.as_ref().clone())),
        None if kind == RateLimitBackendKind::Redis => Err(PluginError::message(
            "security.rate_limit.backend = \"redis\" requires redis.url: register RedisPlugin and set redis.url",
        )),
        None => Ok(None),
    }
}

impl Plugin for SecurityPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<SecurityCapability>();
        #[cfg(feature = "redis")]
        dependencies.after::<kxed_plugin_redis::RedisPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<SecurityConfig>()?;
        let metrics = SecurityMetrics::default();
        let key = ClientKey::new(&config.trusted_proxy, self.rate_key.clone());
        let rate = rate_stage(&ctx, &config, key, metrics.clone())?;
        // 同进程的其它 plugin 要拿「实际生效的加固策略」做交叉校验（例如
        // Livecell 判断 CSP 与 body limit 会不会封死页面），只读配置仓库
        // 分不清「运维显式关闭」与「本 binary 根本没装 SecurityPlugin」。
        ctx.provide(config.as_ref().clone())?;
        ctx.provide(metrics.clone())?;
        let transform = build_transform(config.as_ref(), rate, metrics)?;
        ctx.http_transform(HttpStage::Security, transform)
    }
}

fn warn_process_local() {
    tracing::warn!(
        "security: this process is part of a cluster but rate limits are counted per process, so the effective limit is the configured value times the number of processes; register RedisPlugin with redis.url (facade feature security-redis) so security.rate_limit.backend = \"auto\" shares one counter"
    );
}
