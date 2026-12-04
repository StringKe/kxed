//! 可靠推送：为 `delivery = reliable` 的 subscription 分配每 topic 单调序号并保留日志，断线重连按序号补发。
//! 插件提供 [`ReliablePush`] 的宿主实现，没有它时 `delivery = reliable` 的订阅启动失败。

mod config;
mod memory;
#[cfg(feature = "reliable-push-redis")]
mod redis;

pub use config::ReliablePushConfig;

use kxed_core::plugin::{
    Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun, ProcessLocalProbe,
};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use kxed_runtime::procedure::{ReliablePush, SharedReliablePush};
use std::sync::Arc;

const PROCESS_LOCAL: &str = "reliable_push.backend = \"memory\" numbers and buffers events per process, so clients reconnecting to another node cannot resume by seq; set reliable_push.backend = \"redis\" with RedisPlugin and redis.url (facade feature reliable-push-redis), or set fabric.allow_process_local = [\"reliable_push\"]";

/// 可靠推送插件：默认使用进程内内存后端；配置 `reliable_push.backend = "redis"` 时支持跨进程与重启后按序号补发。
#[derive(Default)]
pub struct ReliablePushPlugin {
    _private: (),
}

impl ReliablePushPlugin {
    /// 创建默认可靠推送插件实例。
    pub fn new() -> Self {
        Self::default()
    }
}

fn uses_shared_redis(probe: &ProcessLocalProbe, backend: &str) -> PluginResult<bool> {
    match backend {
        "memory" => Ok(false),
        "redis" | "valkey" if pool_provided(probe)? => Ok(true),
        "redis" | "valkey" => Err(PluginError::config(
            if cfg!(feature = "reliable-push-redis") {
                "reliable_push.backend = \"redis\" requires redis.url: register RedisPlugin and set redis.url"
            } else {
                "reliable_push.backend = \"redis\" requires the kxed feature `reliable-push-redis` or `cluster-backends` (kxed-plugins feature `reliable-push-redis`)"
            },
        )),
        other => Err(PluginError::config(format!(
            "reliable_push.backend must be memory or redis (alias: valkey), not {other}"
        ))),
    }
}

#[cfg(feature = "reliable-push-redis")]
fn pool_provided(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    crate::redis::RedisPlugin::provides_pool(probe)
}

#[cfg(not(feature = "reliable-push-redis"))]
fn pool_provided(_: &ProcessLocalProbe) -> PluginResult<bool> {
    Ok(false)
}

impl Plugin for ReliablePushPlugin {
    fn declare(&self, _declaration: &mut PluginDeclaration) {
        #[cfg(feature = "reliable-push-redis")]
        _declaration.after::<crate::redis::RedisPlugin>();
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let config = probe.config::<ReliablePushConfig>()?;
        Ok(if uses_shared_redis(probe, &config.backend)? {
            Vec::new()
        } else {
            vec![ProcessLocalUse::new(
                ProcessLocalSurface::ReliablePush,
                PROCESS_LOCAL,
            )]
        })
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<ReliablePushConfig>()?;
        uses_shared_redis(probe, &config.backend).map(drop)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<ReliablePushConfig>()?;
        let probe = ctx.process_local_probe()?;
        let shared = uses_shared_redis(&probe, &config.backend)?;
        let push: Arc<dyn ReliablePush> = if shared {
            #[cfg(feature = "reliable-push-redis")]
            {
                let pool = ctx.require_state::<crate::redis::RedisPool>()?;
                let key_prefix = if probe.configured("reliable_push.key_prefix")? {
                    config.key_prefix.clone()
                } else {
                    ctx.config::<kxed_core::crypto::AppConfig>()?
                        .redis_prefix("push:")
                };
                Arc::new(crate::reliable_push::redis::RedisPush::new(
                    (*pool).clone(),
                    config.retention,
                    key_prefix,
                ))
            }
            #[cfg(not(feature = "reliable-push-redis"))]
            unreachable!("checked by uses_shared_redis")
        } else {
            if let Ok(topology) = ctx.require_state::<ProcessTopology>() {
                topology.when_clustered(|| {
                    tracing::warn!("reliable_push: this process is part of a cluster but reliable_push.backend = \"memory\" is process-local; set reliable_push.backend = \"redis\" with RedisPlugin and redis.url (facade feature reliable-push-redis)");
                });
            }
            Arc::new(memory::MemoryPush::new(config.retention))
        };
        ctx.provide(SharedReliablePush::new(push))?;
        Ok(())
    }
}
