//! 统一 Outbox 唤醒信号句柄：无 Redis 时走进程内 `Notify`，启用 `redis` 特性且存在 `RedisPool` 时自动附加 `RedisWakeupBus` 跨进程唤醒。

#[cfg(any(feature = "domain-events", feature = "notify", feature = "search"))]
use kxed_core::plugin::{PluginRun, PluginStopToken};
#[cfg(any(feature = "domain-events", feature = "notify", feature = "search"))]
use std::sync::Arc;
#[cfg(any(feature = "domain-events", feature = "notify", feature = "search"))]
use tokio::sync::Notify;

#[cfg(all(
    feature = "redis",
    any(feature = "domain-events", feature = "notify", feature = "search")
))]
use super::wakeup::{run_redis_wakeup_bridge, RedisWakeupBus};
#[cfg(all(
    feature = "redis",
    any(feature = "domain-events", feature = "notify", feature = "search")
))]
use crate::redis::RedisPool;

/// 按 `AppConfig::effective_slug()` 派生统一的跨进程 Outbox 唤醒频道名：
/// `kxed:pubsub:{slug}:{component}:wakeup`（未配置应用 slug/name 时使用 `default`）。
pub fn wakeup_channel_name(slug: Option<&str>, component: &str) -> String {
    let scope = slug
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default");
    format!("kxed:pubsub:{scope}:{component}:wakeup")
}

/// 统一 Outbox 唤醒信号：同步触发本进程 `Notify`，并在接入 `RedisPlugin` 时以单飞异步方式广播跨进程唤醒。
#[cfg(any(feature = "domain-events", feature = "notify", feature = "search"))]
#[derive(Clone, Debug)]
pub(crate) struct OutboxWakeup {
    local: Arc<Notify>,
    #[cfg(feature = "redis")]
    redis: Option<(RedisWakeupBus, RedisPool)>,
}

#[cfg(any(feature = "domain-events", feature = "notify", feature = "search"))]
impl Default for OutboxWakeup {
    fn default() -> Self {
        Self::local()
    }
}

#[cfg(any(feature = "domain-events", feature = "notify", feature = "search"))]
impl OutboxWakeup {
    /// 构造纯本进程唤醒信号（无 Redis）。
    pub(crate) fn local() -> Self {
        Self::from_notify(Arc::new(Notify::new()))
    }

    /// 包装已有本进程 `Notify`（测试或手工构造使用）。
    pub(crate) fn from_notify(local: Arc<Notify>) -> Self {
        Self {
            local,
            #[cfg(feature = "redis")]
            redis: None,
        }
    }

    /// 从插件启动上下文自动装配：当存在 `RedisPool` 且启用 `redis` 特性时自动绑定 `kxed:pubsub:{slug}:{component}:wakeup`。
    pub(crate) fn from_plugin_run(ctx: &PluginRun, component: &str) -> Self {
        let local = Arc::new(Notify::new());
        #[cfg(feature = "redis")]
        {
            if let Some(pool) = ctx.app_state().get::<RedisPool>() {
                let slug = ctx
                    .config::<kxed_core::crypto::AppConfig>()
                    .ok()
                    .and_then(|cfg| cfg.effective_slug());
                let channel = wakeup_channel_name(slug.as_deref(), component);
                let pool = (*pool).clone();
                let bus = RedisWakeupBus::with_local_notifier(
                    channel,
                    Arc::clone(&local),
                    Some(pool.clone()),
                );
                return Self {
                    local,
                    redis: Some((bus, pool)),
                };
            }
        }
        #[cfg(not(feature = "redis"))]
        let _ = (ctx, component);
        Self::from_notify(local)
    }

    /// 返回共享的本进程 `Notify`（供只接收 `Arc<Notify>` 的循环使用）。
    #[cfg(feature = "domain-events")]
    pub(crate) fn local_notifier(&self) -> Arc<Notify> {
        Arc::clone(&self.local)
    }

    /// 触发本进程即时唤醒；若已绑定 `RedisPool`，同步以单飞合并模式异步发布到 Redis 频道，绝不阻塞业务路径。
    pub(crate) fn trigger(&self) {
        #[cfg(feature = "redis")]
        if let Some((bus, _)) = &self.redis {
            bus.notify_async();
            return;
        }
        self.local.notify_one();
    }

    /// 等待下一次本地或跨进程转发过来的唤醒信号。
    #[cfg(any(feature = "notify", feature = "search"))]
    pub(crate) async fn notified(&self) {
        self.local.notified().await;
    }

    /// 在后台 Relay 中运行跨进程 Redis 订阅桥接循环；未启用或无 `RedisPool` 时立即返回。
    pub(crate) async fn run_subscriber_bridge(&self, stop: PluginStopToken) {
        #[cfg(feature = "redis")]
        if let Some((bus, pool)) = &self.redis {
            run_redis_wakeup_bridge(
                pool.clone(),
                bus.channel().to_owned(),
                Arc::clone(&self.local),
                stop,
            )
            .await;
        }
        #[cfg(not(feature = "redis"))]
        let _ = stop;
    }

    #[cfg(all(test, feature = "redis", feature = "testing"))]
    pub(crate) fn redis_channel(&self) -> Option<&str> {
        self.redis.as_ref().map(|(bus, _)| bus.channel())
    }
}
