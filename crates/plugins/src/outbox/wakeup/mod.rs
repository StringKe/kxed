//! 跨进程 Redis Pub/Sub Outbox 唤醒器（开启 `redis` feature 可用）：
//! 发布侧 `RedisWakeupBus` 同步触发本进程 `Notify` 并尽力发布（Cluster 优先 `SPUBLISH` 避开全集群广播风暴，低版本回退 `PUBLISH`）；
//! 订阅侧 `RedisWakeupSubscriber` 经独立连接订阅（Cluster 优先 `SSUBSCRIBE`），断线重连或拓扑变更后自动重订并触发补扫。

#[cfg(any(
    test,
    feature = "domain-events",
    feature = "notify",
    feature = "search"
))]
mod bridge;
#[cfg(test)]
pub(crate) mod mock_server;
mod subscriber;
#[cfg(test)]
#[path = "../wakeup_tests.rs"]
mod wakeup_tests;

#[cfg(any(
    test,
    feature = "domain-events",
    feature = "notify",
    feature = "search"
))]
pub(crate) use bridge::run_redis_wakeup_bridge;
pub use subscriber::RedisWakeupSubscriber;

use crate::redis::{RedisPool, escape_hash_tag};
use fred::interfaces::{ClientLike, PubsubInterface};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::Notify;

const DEFAULT_PUBLISH_TIMEOUT: Duration = Duration::from_millis(500);

/// 为 Sharded Pub/Sub 构造带 `{hash}` 标签的频道名，避免频道内 `{`/`}`/`%` 截断或抢占槽位。
pub(crate) fn sharded_channel_name(channel: &str) -> String {
    if channel.is_empty() {
        return "{%00}".to_owned();
    }
    format!("{{{}}}", escape_hash_tag(channel))
}

pub(super) fn is_sharded_pubsub_unsupported(error: &fred::error::Error) -> bool {
    let details = error.details().to_ascii_lowercase();
    details.contains("unknown command")
        || details.contains("not supported")
        || details.contains("unsupported")
}

/// 跨进程 Outbox 唤醒发布总线：同时持有进程内 `Notify` 与可选 `RedisPool`。
#[derive(Clone)]
pub struct RedisWakeupBus {
    channel: String,
    sharded_channel: String,
    local: Arc<Notify>,
    redis: Option<RedisPool>,
    publish_timeout: Duration,
    sharded_fallback: Arc<AtomicBool>,
    publish_pending: Arc<AtomicBool>,
    publish_in_flight: Arc<AtomicBool>,
}

impl std::fmt::Debug for RedisWakeupBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedisWakeupBus")
            .field("channel", &self.channel)
            .field("has_redis", &self.redis.is_some())
            .field("publish_timeout", &self.publish_timeout)
            .finish()
    }
}

impl RedisWakeupBus {
    /// 构造唤醒发布总线；`redis` 为 `None` 时自动退化为纯本进程 `Notify` 唤醒。
    pub fn new(channel: impl Into<String>, redis: Option<RedisPool>) -> Self {
        Self::with_local_notifier(channel, Arc::new(Notify::new()), redis)
    }

    /// 使用既有本进程 `Notify` 构造唤醒发布总线，便于与现有 Relay 本地唤醒信号共享句柄。
    pub fn with_local_notifier(
        channel: impl Into<String>,
        local: Arc<Notify>,
        redis: Option<RedisPool>,
    ) -> Self {
        let channel = channel.into();
        let sharded_channel = sharded_channel_name(&channel);
        Self {
            channel,
            sharded_channel,
            local,
            redis,
            publish_timeout: DEFAULT_PUBLISH_TIMEOUT,
            sharded_fallback: Arc::new(AtomicBool::new(false)),
            publish_pending: Arc::new(AtomicBool::new(false)),
            publish_in_flight: Arc::new(AtomicBool::new(false)),
        }
    }

    #[must_use]
    pub fn with_publish_timeout(mut self, timeout: Duration) -> Self {
        self.publish_timeout = timeout.max(Duration::from_millis(10));
        self
    }

    pub fn channel(&self) -> &str {
        &self.channel
    }

    pub fn local_notifier(&self) -> Arc<Notify> {
        Arc::clone(&self.local)
    }

    /// 仅唤醒本进程等待者（无网络 I/O）。
    pub fn trigger_local(&self) {
        self.local.notify_one();
    }

    /// 立即唤醒本进程，并在配置了 Redis 时以单飞合并方式在后台异步发布唤醒信号；绝不阻塞调用方。
    pub fn notify_async(&self) {
        self.local.notify_one();
        if self.redis.is_none() {
            return;
        }
        self.publish_pending.store(true, Ordering::SeqCst);
        if self
            .publish_in_flight
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            self.publish_in_flight.store(false, Ordering::SeqCst);
            return;
        };
        let bus = self.clone();
        handle.spawn(async move {
            loop {
                bus.publish_pending.store(false, Ordering::SeqCst);
                bus.publish_remote().await;
                if !bus.publish_pending.swap(false, Ordering::SeqCst) {
                    bus.publish_in_flight.store(false, Ordering::SeqCst);
                    if !bus.publish_pending.load(Ordering::SeqCst)
                        || bus
                            .publish_in_flight
                            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                            .is_err()
                    {
                        break;
                    }
                }
            }
        });
    }

    /// 立即唤醒本进程，并尽力向 Redis 频道发布跨进程唤醒信号；Cluster 优先 `SPUBLISH`，不支持时自动回退 `PUBLISH`。
    pub async fn notify(&self) {
        self.local.notify_one();
        self.publish_remote().await;
    }

    async fn publish_remote(&self) {
        let Some(pool) = &self.redis else {
            return;
        };
        let client = pool.next_connected();
        if client.is_clustered() && !self.sharded_fallback.load(Ordering::Relaxed) {
            let fut = client.spublish::<i64, _, _>(self.sharded_channel.as_str(), "1");
            match tokio::time::timeout(self.publish_timeout, fut).await {
                Ok(Ok(_)) => return,
                Ok(Err(error)) if is_sharded_pubsub_unsupported(&error) => {
                    self.sharded_fallback.store(true, Ordering::Relaxed);
                    tracing::warn!(channel = %self.channel, error = %error, "outbox redis SPUBLISH unsupported, falling back to PUBLISH");
                }
                Ok(Err(error)) => {
                    tracing::warn!(channel = %self.channel, error = %error, "outbox redis sharded wakeup publish failed, falling back to poll");
                    return;
                }
                Err(_) => {
                    tracing::warn!(channel = %self.channel, timeout_ms = self.publish_timeout.as_millis() as u64, "outbox redis sharded wakeup publish timed out, falling back to poll");
                    return;
                }
            }
        }
        let fut = client.publish::<i64, _, _>(self.channel.as_str(), "1");
        match tokio::time::timeout(self.publish_timeout, fut).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                tracing::warn!(channel = %self.channel, error = %error, "outbox redis wakeup publish failed, falling back to poll");
            }
            Err(_) => {
                tracing::warn!(channel = %self.channel, timeout_ms = self.publish_timeout.as_millis() as u64, "outbox redis wakeup publish timed out, falling back to poll");
            }
        }
    }
}
