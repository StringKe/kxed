use crate::layer::{build_transform, RateStage};
use crate::rate::ClientKey;
use crate::{SecurityConfig, SecurityMetrics};
use kxed_core::plugin::{
    HttpStage, Plugin, PluginCapability, PluginDependencies, PluginError, PluginFuture,
    PluginResult, PluginStart,
};
use kxed_core::ProcessTopology;

pub struct SecurityCapability;

impl PluginCapability for SecurityCapability {}

#[derive(Clone, Copy, Debug, Default)]
pub struct SecurityPlugin {
    #[cfg(feature = "redis")]
    shared_rate_limit: bool,
}

impl SecurityPlugin {
    /// 限流在进程内计数，N 个进程的整体上限是配置值的 N 倍；启动时已在集群中的进程须设
    /// `security.rate_limit.per_process_in_cluster = true` 承认这一点，否则 start 失败。
    pub const fn new() -> Self {
        Self {
            #[cfg(feature = "redis")]
            shared_rate_limit: false,
        }
    }

    /// 限流计数存在 `RedisPlugin` 的 Redis 里，集群内所有进程共用同一个计数。
    #[cfg(feature = "redis")]
    pub const fn redis() -> Self {
        Self {
            shared_rate_limit: true,
        }
    }

    #[cfg_attr(not(feature = "redis"), allow(unused_variables))]
    fn rate_stage(
        &self,
        ctx: &PluginStart,
        config: &SecurityConfig,
        key: ClientKey,
        metrics: SecurityMetrics,
    ) -> PluginResult<RateStage> {
        #[cfg(feature = "redis")]
        if self.shared_rate_limit {
            let pool = ctx
                .require_state::<kxed_plugin_redis::RedisPool>()?
                .as_ref()
                .clone();
            let limits =
                crate::shared_rate::SharedLimits::new(pool, &config.rate_limit, key, metrics);
            return Ok(RateStage::Shared(limits));
        }
        let topology = ctx.require_state::<ProcessTopology>()?;
        if topology.is_clustered() && !config.rate_limit.per_process_in_cluster {
            return Err(PluginError::message(
                "security rate limits are counted per process but this process is clustered; use SecurityPlugin::redis() (facade feature security-redis) or set security.rate_limit.per_process_in_cluster = true",
            ));
        }
        // seeds 为空、运行期才被加入集群的进程已经在服务，不能再失败，只能告警。
        topology.when_clustered(move || {
            metrics.mark_process_local_clustered();
            warn_process_local();
        });
        Ok(RateStage::Process(key))
    }
}

impl Plugin for SecurityPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<SecurityCapability>();
        #[cfg(feature = "redis")]
        if self.shared_rate_limit {
            dependencies.require_capability::<kxed_plugin_redis::RedisCapability>();
        }
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<SecurityConfig>()?;
            let metrics = SecurityMetrics::default();
            let key = ClientKey::new(&config.trusted_proxy);
            let rate = self.rate_stage(&ctx, &config, key, metrics.clone())?;
            // 同进程的其它 plugin 要拿「实际生效的加固策略」做交叉校验（例如
            // Livecell 判断 CSP 与 body limit 会不会封死页面），只读配置仓库
            // 分不清「运维显式关闭」与「本 binary 根本没装 SecurityPlugin」。
            ctx.provide(config.as_ref().clone())?;
            ctx.provide(metrics.clone())?;
            let transform = build_transform(config.as_ref(), rate, metrics)?;
            ctx.http_transform(HttpStage::Security, transform)
        })
    }
}

fn warn_process_local() {
    tracing::warn!(
        "security: this process is part of a cluster but rate limits are counted per process, so the effective limit is the configured value times the number of processes; use SecurityPlugin::redis() (facade feature security-redis) to share one counter"
    );
}
