use crate::layer::{build_transform, RateStage};
use crate::rate::{ClientKey, RateKeyFn};
use crate::{RateLimitBackendKind, SecurityConfig, SecurityMetrics};
use axum::http::HeaderMap;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::fmt;
use std::sync::Arc;

pub struct SecurityCapability;

impl PluginCapability for SecurityCapability {}

/// 限流计数后端由 `security.rate_limit.backend` 决定：`memory`（缺省）在进程内计数，N 个进程的整体上限是配置值的 N 倍，
/// 启动时已在集群中的进程须在 `fabric.allow_process_local` 列出 `rate_limit` 承认，否则 start 失败；
/// `redis` 让集群内所有进程共用 `RedisPlugin` 连接池上的一个计数。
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

fn rate_stage(
    ctx: &PluginRun,
    process_local: &[ProcessLocalUse],
    config: &SecurityConfig,
    key: ClientKey,
    metrics: SecurityMetrics,
) -> PluginResult<RateStage> {
    #[cfg(feature = "storage-redis")]
    if process_local.is_empty() {
        let pool = ctx.require_state::<kxed_plugin_redis::RedisPool>()?;
        let limits = crate::shared_rate::SharedLimits::new(
            pool.as_ref().clone(),
            &config.rate_limit,
            key,
            metrics,
        );
        return Ok(RateStage::Shared(limits));
    }
    #[cfg(not(feature = "storage-redis"))]
    let _ = (config, process_local);
    let topology = ctx.require_state::<ProcessTopology>()?;
    // seeds 为空、运行期才被加入集群的进程已经在服务，不能再失败，只能告警。
    topology.when_clustered(move || {
        metrics.mark_process_local_clustered();
        warn_process_local();
    });
    Ok(RateStage::Process(key))
}

/// 只读配置与注册清单：`redis` 缺连接池时失败，`memory` 不看连接池；预检与 start 都经这里。
fn shared_counter(probe: &ProcessLocalProbe, kind: RateLimitBackendKind) -> PluginResult<bool> {
    match kind {
        RateLimitBackendKind::Memory => Ok(false),
        RateLimitBackendKind::Redis if pool_provided(probe)? => Ok(true),
        RateLimitBackendKind::Redis => {
            Err(PluginError::message(if cfg!(feature = "storage-redis") {
                "security.rate_limit.backend = \"redis\" requires redis.url: register RedisPlugin and set redis.url"
            } else {
                "security.rate_limit.backend = \"redis\" requires the kxed feature `security-redis` (kxed-plugin-security feature `storage-redis`)"
            }))
        }
    }
}

#[cfg(feature = "storage-redis")]
fn pool_provided(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    kxed_plugin_redis::RedisPlugin::provides_pool(probe)
}

#[cfg(not(feature = "storage-redis"))]
fn pool_provided(_: &ProcessLocalProbe) -> PluginResult<bool> {
    Ok(false)
}

const PROCESS_LOCAL: &str = "security rate limits are counted per process, so the effective limit is the configured value times the number of processes; set security.rate_limit.backend = \"redis\" with RedisPlugin and redis.url (facade feature security-redis) to share one counter, or set fabric.allow_process_local = [\"rate_limit\"]";

impl Plugin for SecurityPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<SecurityCapability>();
        #[cfg(feature = "storage-redis")]
        dependencies.after::<kxed_plugin_redis::RedisPlugin>();
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let config = probe.config::<SecurityConfig>()?;
        Ok(if shared_counter(probe, config.rate_limit.backend)? {
            Vec::new()
        } else {
            vec![ProcessLocalUse::new(
                ProcessLocalSurface::RateLimit,
                PROCESS_LOCAL,
            )]
        })
    }

    /// 与 start 共用 `prepare` 与 `shared_counter`：加固策略与限流后端缺依赖在预检阶段给出同一结论。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<SecurityConfig>()?;
        shared_counter(probe, config.rate_limit.backend)?;
        crate::layer::prepare(&config).map(drop)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<SecurityConfig>()?;
        let metrics = SecurityMetrics::default();
        let key = ClientKey::new(&config.trusted_proxy, self.rate_key.clone());
        let process_local = self.process_local_surfaces(&ctx.process_local_probe()?)?;
        let rate = rate_stage(&ctx, &process_local, &config, key, metrics.clone())?;
        // 同进程的其它 plugin 要拿「实际生效的加固策略」做交叉校验（例如
        // Livecell 判断 CSP 与 body limit 会不会封死页面），只读配置仓库
        // 分不清「运维显式关闭」与「本 binary 根本没装 SecurityPlugin」。
        ctx.provide(config.as_ref().clone())?;
        ctx.provide(metrics.clone())?;
        ctx.provide(crate::rate_limiter::RateLimiter::for_stage(
            &ctx,
            &rate,
            config.as_ref(),
        )?)?;
        let transform = build_transform(config.as_ref(), rate, metrics)?;
        ctx.http_transform(HttpStage::Security, transform)
    }
}

fn warn_process_local() {
    tracing::warn!(
        "security: this process is part of a cluster but rate limits are counted per process, so the effective limit is the configured value times the number of processes; set security.rate_limit.backend = \"redis\" with RedisPlugin and redis.url (facade feature security-redis) to share one counter"
    );
}
