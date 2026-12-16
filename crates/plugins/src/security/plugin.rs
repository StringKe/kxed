use crate::security::layer::{build_transform, PluginCorsExemptions, RateStage};
use crate::security::rate::{ClientKey, RateKeyFn};
use crate::security::{CspPreset, RateLimitBackendKind, SecurityConfig, SecurityMetrics};
use axum::http::HeaderMap;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult,
    PluginRun, ProcessLocalProbe,
};
use kxed_core::{AllowedOrigins, ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::fmt;
use std::sync::Arc;

/// `SecurityPlugin` 在 `build` 阶段发布的生效默认 CSP，供下游页面插件（如 `WebSsrPlugin`）自动继承并注入单次请求 nonce。
#[derive(Clone, Debug)]
#[cfg_attr(not(feature = "web-ssr"), allow(dead_code))]
pub(crate) struct EffectiveDefaultCsp(pub(crate) String);

/// [`SecurityPlugin`] 注册后向插件依赖图提供的安全防线能力标记。
pub struct SecurityCapability;

impl PluginCapability for SecurityCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("SecurityPlugin::new()", "security"),
    );
}

/// HTTP 与 WebSocket 边界安全插件，统一安装 `HttpStage::Security` 守卫栈并发布 [`crate::security::RateLimiter`] 与 [`SecurityMetrics`]。
/// 限流计数后端由 `security.rate_limit.backend` 决定：`memory`（默认）在当前进程内计数，多实例集群需显式配置 `fabric.allow_process_local = ["rate_limit"]` 或切换至 `redis` 共享计数。
#[derive(Clone, Default)]
pub struct SecurityPlugin {
    rate_key: Option<Arc<RateKeyFn>>,
    csp_preset: Option<CspPreset>,
}

impl SecurityPlugin {
    /// 以默认客户端 IP 限流键策略构造安全插件。
    pub const fn new() -> Self {
        Self {
            rate_key: None,
            csp_preset: None,
        }
    }

    /// 为未显式配置 `security.headers.content_security_policy` 与 `security.headers.csp_preset` 的场景设置默认 CSP 预设。
    pub const fn with_csp_preset(mut self, preset: CspPreset) -> Self {
        self.csp_preset = Some(preset);
        self
    }

    /// 为全局与分档 HTTP 限流指定自定义键提取闭包；闭包返回 `None` 时回退到客户端 IP。
    /// 安全层在身份认证之前运行，提取值须来自可信入口网关注入头或验签凭据，避免客户端伪造请求头绕过限流。
    pub fn with_rate_limit_key<F>(mut self, key: F) -> Self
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
            .field("rate_key", &self.rate_key.is_some())
            .field("csp_preset", &self.csp_preset)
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
    #[cfg(feature = "security-redis")]
    if process_local.is_empty() {
        let pool = ctx.require_state::<crate::redis::RedisPool>()?;
        let app = ctx.config::<kxed_core::crypto::AppConfig>()?;
        let key_prefix = crate::security::shared_rate::rate_key_prefix(&app);
        let limits = crate::security::shared_rate::SharedLimits::new(
            pool.as_ref().clone(),
            key_prefix,
            &config.rate_limit,
            key,
            metrics,
        );
        return Ok(RateStage::Shared(limits));
    }
    #[cfg(not(feature = "security-redis"))]
    let _ = (config, process_local);
    let topology = ctx.require_state::<ProcessTopology>()?;
    topology.when_clustered(move || {
        metrics.mark_process_local_clustered();
        warn_process_local();
    });
    Ok(RateStage::Process(key))
}

fn shared_counter(probe: &ProcessLocalProbe, kind: RateLimitBackendKind) -> PluginResult<bool> {
    match kind {
        RateLimitBackendKind::Memory => Ok(false),
        RateLimitBackendKind::Redis if pool_provided(probe)? => Ok(true),
        RateLimitBackendKind::Redis => {
            Err(PluginError::message(if cfg!(feature = "security-redis") {
                "security.rate_limit.backend = \"redis\" requires redis.url: register RedisPlugin and set redis.url"
            } else {
                "security.rate_limit.backend = \"redis\" requires the kxed feature `security-redis` or `cluster-backends` (kxed-plugins feature `security-redis`)"
            }))
        }
    }
}

#[cfg(feature = "security-redis")]
fn pool_provided(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    crate::redis::RedisPlugin::provides_pool(probe)
}

#[cfg(not(feature = "security-redis"))]
fn pool_provided(_: &ProcessLocalProbe) -> PluginResult<bool> {
    Ok(false)
}

#[cfg(feature = "session")]
fn session_plugin_registered(probe: &ProcessLocalProbe) -> bool {
    probe.is_registered::<crate::session::SessionPlugin>()
}

#[cfg(not(feature = "session"))]
fn session_plugin_registered(_probe: &ProcessLocalProbe) -> bool {
    false
}

const PROCESS_LOCAL: &str = "security rate limits are counted per process, so the effective limit is the configured value times the number of processes; set security.rate_limit.backend = \"redis\" with RedisPlugin and redis.url (facade feature security-redis) to share one counter, or set fabric.allow_process_local = [\"rate_limit\"]";

impl Plugin for SecurityPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<SecurityCapability>();
        #[cfg(feature = "security-redis")]
        dependencies.after::<crate::redis::RedisPlugin>();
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

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<SecurityConfig>()?;
        shared_counter(probe, config.rate_limit.backend)?;
        crate::security::layer::prepare(&config, None, &[], &PluginCorsExemptions::default())
            .map(drop)
    }

    /// 在 `build` 阶段发布 `AllowedOrigins` 与生效默认 CSP，确保下游插件能在 `start` 时读取。
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let config = ctx.config::<SecurityConfig>()?;
        ctx.provide(AllowedOrigins::new(config.cors.allow_origins.clone()))?;
        ctx.provide(EffectiveDefaultCsp(
            config.headers.effective_csp(self.csp_preset).to_owned(),
        ))?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<SecurityConfig>()?;
        let metrics = SecurityMetrics::default();
        let key = ClientKey::new(&config.trusted_proxy, self.rate_key.clone());
        let probe = ctx.process_local_probe()?;
        let process_local = self.process_local_surfaces(&probe)?;
        let has_session = session_plugin_registered(&probe);
        let rate = rate_stage(&ctx, &process_local, &config, key, metrics.clone())?;
        // 将生效的 SecurityConfig 发布到 AppState，供下游插件区分「未注册 SecurityPlugin」与「显式调整安全配置」。
        ctx.provide(config.as_ref().clone())?;
        ctx.provide(metrics.clone())?;
        let limiter =
            crate::security::rate_limiter::RateLimiter::for_stage(&ctx, &rate, config.as_ref())?;
        ctx.provide(crate::security::rate_limiter::procedure::layers(
            limiter.clone(),
        ))?;
        ctx.provide(limiter)?;
        let extra_ws_exempt = plugin_ws_origin_exempt_paths(&ctx);
        let extra_cors_exempt = plugin_cors_exemptions(&ctx);
        let transform = build_transform(
            config.as_ref(),
            rate,
            metrics,
            has_session,
            self.csp_preset,
            &extra_ws_exempt,
            &extra_cors_exempt,
        )?;
        ctx.http_transform(HttpStage::Security, transform)
    }
}

/// 收集在 `build` 阶段注册的非浏览器服务端 WebSocket 端点路径（如 `MeshPlugin`），避免同端口被 CSWSH 守卫误拦。
fn plugin_ws_origin_exempt_paths(ctx: &PluginRun) -> Vec<String> {
    #[cfg(feature = "mesh")]
    {
        ctx.app_state()
            .get::<crate::mesh::MeshEndpointPath>()
            .map(|mesh_path| vec![mesh_path.0.clone()])
            .unwrap_or_default()
    }
    #[cfg(not(feature = "mesh"))]
    {
        let _ = ctx;
        Vec::new()
    }
}

/// 收集在 `build` 阶段由站点插件（如 `WebSsrPlugin`）声明的静态资产与 PWA 根文件 CORS 豁免路径，避免注入 `Vary: Origin` 破坏离线缓存。
fn plugin_cors_exemptions(ctx: &PluginRun) -> PluginCorsExemptions {
    #[cfg(feature = "web-ssr")]
    {
        ctx.app_state()
            .get::<crate::web_ssr::WebSsrCorsExemptPaths>()
            .map(|exempt| PluginCorsExemptions {
                prefixes: exempt.prefixes.clone(),
                paths: exempt.exact_paths.clone(),
            })
            .unwrap_or_default()
    }
    #[cfg(not(feature = "web-ssr"))]
    {
        let _ = ctx;
        PluginCorsExemptions::default()
    }
}

fn warn_process_local() {
    tracing::warn!(
        "security: this process is part of a cluster but rate limits are counted per process, so the effective limit is the configured value times the number of processes; set security.rate_limit.backend = \"redis\" with RedisPlugin and redis.url (facade feature security-redis) to share one counter"
    );
}
