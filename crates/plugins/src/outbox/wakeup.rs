//! 跨进程 Redis Pub/Sub Outbox 唤醒器（开启 `redis` feature 可用）：
//! 发布侧 `RedisWakeupBus` 同步触发本进程 `Notify` 并尽力发布（Cluster 优先 `SPUBLISH` 避开全集群广播风暴，低版本回退 `PUBLISH`）；
//! 订阅侧 `RedisWakeupSubscriber` 经独立连接订阅（Cluster 优先 `SSUBSCRIBE`），断线重连或拓扑变更后自动重订并触发补扫。

use crate::redis::{escape_hash_tag, RedisPool};
use fred::interfaces::{ClientLike, EventInterface, PubsubInterface};
use fred::prelude::Client as RedisClient;
use fred::types::{ClusterStateChange, Message};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, Notify};
use tokio::task::JoinHandle;

const DEFAULT_PUBLISH_TIMEOUT: Duration = Duration::from_millis(500);
const DEFAULT_SUBSCRIBE_TIMEOUT: Duration = Duration::from_secs(5);
const RESUBSCRIBE_RETRY_DELAY: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PubsubMode {
    Legacy,
    Sharded,
}

/// 为 Sharded Pub/Sub 构造带 `{hash}` 标签的频道名，避免频道内 `{`/`}`/`%` 截断或抢占槽位。
pub(crate) fn sharded_channel_name(channel: &str) -> String {
    if channel.is_empty() {
        return "{%00}".to_owned();
    }
    format!("{{{}}}", escape_hash_tag(channel))
}

fn is_sharded_pubsub_unsupported(error: &fred::error::Error) -> bool {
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
        let channel = channel.into();
        let sharded_channel = sharded_channel_name(&channel);
        Self {
            channel,
            sharded_channel,
            local: Arc::new(Notify::new()),
            redis,
            publish_timeout: DEFAULT_PUBLISH_TIMEOUT,
            sharded_fallback: Arc::new(AtomicBool::new(false)),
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

    /// 立即唤醒本进程，并尽力向 Redis 频道发布跨进程唤醒信号；Cluster 优先 `SPUBLISH`，不支持时自动回退 `PUBLISH`。
    pub async fn notify(&self) {
        self.local.notify_one();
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

/// 跨进程 Redis Pub/Sub 唤醒订阅器：使用独立克隆连接，避免进入 pubsub 态污染业务命令池。
pub struct RedisWakeupSubscriber {
    channel: String,
    active: Option<ActiveSubscription>,
}

struct ActiveSubscription {
    client: RedisClient,
    conn_task: JoinHandle<()>,
    messages: broadcast::Receiver<Message>,
    reconnects: broadcast::Receiver<fred::types::config::Server>,
    cluster_changes: broadcast::Receiver<Vec<ClusterStateChange>>,
    mode: PubsubMode,
    wire_channel: String,
    clustered: bool,
    needs_resubscribe: bool,
}

impl ActiveSubscription {
    async fn try_resubscribe(&self) -> bool {
        let call = async {
            match self.mode {
                PubsubMode::Sharded => self.client.ssubscribe(self.wire_channel.as_str()).await,
                PubsubMode::Legacy => self.client.subscribe(self.wire_channel.as_str()).await,
            }
        };
        match tokio::time::timeout(DEFAULT_SUBSCRIBE_TIMEOUT, call).await {
            Ok(Ok(())) => true,
            Ok(Err(error)) => {
                tracing::warn!(channel = %self.wire_channel, mode = ?self.mode, error = %error, "outbox redis wakeup resubscribe failed, will retry");
                false
            }
            Err(_) => {
                tracing::warn!(channel = %self.wire_channel, mode = ?self.mode, "outbox redis wakeup resubscribe timed out, will retry");
                false
            }
        }
    }
}

async fn establish_subscription(
    client: &RedisClient,
    channel: &str,
    sharded: &str,
    clustered: bool,
) -> Result<(PubsubMode, String), fred::error::Error> {
    client.wait_for_connect().await?;
    if !clustered {
        client.subscribe(channel).await?;
        return Ok((PubsubMode::Legacy, channel.to_owned()));
    }
    match client.ssubscribe(sharded).await {
        Ok(()) => Ok((PubsubMode::Sharded, sharded.to_owned())),
        Err(error) if is_sharded_pubsub_unsupported(&error) => {
            tracing::warn!(channel = %channel, error = %error, "outbox redis SSUBSCRIBE unsupported, falling back to SUBSCRIBE");
            client.subscribe(channel).await?;
            Ok((PubsubMode::Legacy, channel.to_owned()))
        }
        Err(error) => Err(error),
    }
}

impl RedisWakeupSubscriber {
    /// 创建一个未连接（降级静默）的占位订阅器，便于无 Redis 配置时统一控制流。
    pub fn disabled(channel: impl Into<String>) -> Self {
        Self {
            channel: channel.into(),
            active: None,
        }
    }

    /// 从现有 [`RedisPool`] 克隆独立连接并订阅唤醒频道；Cluster 优先 `SSUBSCRIBE`，不支持时回退 `SUBSCRIBE`，失败自动降级轮询。
    pub async fn connect(pool: &RedisPool, channel: impl Into<String>) -> Self {
        let channel = channel.into();
        let sharded = sharded_channel_name(&channel);
        let client = pool.next().clone_new();
        let clustered = client.is_clustered();
        let messages = client.message_rx();
        let conn_client = client.clone();
        let conn_task = tokio::spawn(async move {
            let _ = conn_client.connect().await;
        });
        let subscribed = tokio::time::timeout(
            DEFAULT_SUBSCRIBE_TIMEOUT,
            establish_subscription(&client, &channel, &sharded, clustered),
        )
        .await;
        match subscribed {
            Ok(Ok((mode, wire_channel))) => {
                // 首次连接与订阅完成后再监听重连与拓扑变更，避免初始连接事件触发多余补扫。
                let reconnects = client.reconnect_rx();
                let cluster_changes = client.cluster_change_rx();
                Self {
                    channel,
                    active: Some(ActiveSubscription {
                        client,
                        conn_task,
                        messages,
                        reconnects,
                        cluster_changes,
                        mode,
                        wire_channel,
                        clustered,
                        needs_resubscribe: false,
                    }),
                }
            }
            Ok(Err(error)) => {
                tracing::warn!(channel = %channel, error = %error, "outbox redis wakeup subscribe failed, falling back to poll");
                conn_task.abort();
                Self::disabled(channel)
            }
            Err(_) => {
                tracing::warn!(channel = %channel, "outbox redis wakeup subscribe timed out, falling back to poll");
                conn_task.abort();
                Self::disabled(channel)
            }
        }
    }

    /// 当前是否处于活跃订阅态（`false` 表示已降级为纯轮询）。
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// 当前是否使用 Cluster Sharded Pub/Sub（`SSUBSCRIBE`）。
    pub fn is_sharded(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|sub| sub.mode == PubsubMode::Sharded)
    }

    pub fn channel(&self) -> &str {
        &self.channel
    }

    /// 等待下一次跨进程唤醒信号；断线重连或集群槽位迁移后会自动重新订阅并触发一次补扫。
    /// 若已降级或底层订阅通道关闭，将持续挂起把调度权交给外层 `poll_interval` 兜底。
    pub async fn wait(&mut self) {
        if self.recv_event().await.is_none() {
            std::future::pending::<()>().await;
        }
    }

    /// 等待一次订阅事件或重连补扫；返回 `None` 表示底层订阅已失效（外层可按需重建订阅或仅靠轮询兜底）。
    pub async fn recv_event(&mut self) -> Option<()> {
        loop {
            let sub = self.active.as_mut()?;
            let needs_retry = sub.needs_resubscribe;
            let clustered = sub.clustered;
            tokio::select! {
                msg = sub.messages.recv() => match msg {
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => return Some(()),
                    Err(broadcast::error::RecvError::Closed) => {
                        self.disable_in_place();
                        return None;
                    }
                },
                reconnected = sub.reconnects.recv() => match reconnected {
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {
                        sub.needs_resubscribe = !sub.try_resubscribe().await;
                        return Some(());
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        self.disable_in_place();
                        return None;
                    }
                },
                changed = sub.cluster_changes.recv(), if clustered => match changed {
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {
                        sub.needs_resubscribe = !sub.try_resubscribe().await;
                        return Some(());
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        self.disable_in_place();
                        return None;
                    }
                },
                () = tokio::time::sleep(RESUBSCRIBE_RETRY_DELAY), if needs_retry => {
                    if sub.try_resubscribe().await {
                        sub.needs_resubscribe = false;
                        return Some(());
                    }
                }
            }
        }
    }

    /// 主动关闭独立订阅连接并回收后台任务。
    pub async fn close(mut self) {
        if let Some(sub) = self.active.take() {
            let _ = tokio::time::timeout(Duration::from_secs(1), sub.client.quit()).await;
            sub.conn_task.abort();
        }
    }

    fn disable_in_place(&mut self) {
        if let Some(sub) = self.active.take() {
            sub.conn_task.abort();
        }
    }
}

impl Drop for RedisWakeupSubscriber {
    fn drop(&mut self) {
        self.disable_in_place();
    }
}

#[cfg(test)]
#[path = "wakeup_tests.rs"]
mod wakeup_tests;
