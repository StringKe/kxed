//! 全副本跨进程广播总线：有 Redis 时自动走 Pub/Sub，无 Redis 时无缝降级单进程 `tokio::sync::broadcast`。

use super::channel::BroadcastChannelName;
use super::envelope::{SenderId, encode_envelope};
use super::protocol::is_sharded_pubsub_unsupported;
use super::stop::StopMonitor;
use super::subscriber::{SubscriberContext, run_redis_subscriber};
use super::subscription::{
    BroadcastSubscription, LocalCleanup, LocalSubscriber, LocalTopicMap, RawBroadcastSubscription,
};
use super::types::{BroadcastError, BroadcastSubscribeOptions, RawBroadcastItem, ReadyState};
use crate::redis::{RedisError, RedisPool};
use fred::interfaces::{ClientLike, PubsubInterface};
use fred::types::Value;
use kxed_core::crypto::AppConfig;
use kxed_core::plugin::{AppState, PluginStopToken};
use kxed_core::{AppCtx, ConfigRepository};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, watch};

const DEFAULT_PUBLISH_TIMEOUT: Duration = Duration::from_secs(2);
const MIN_PUBLISH_TIMEOUT: Duration = Duration::from_millis(10);

struct BroadcastBusInner {
    slug: Option<String>,
    sender_id: SenderId,
    sender_hex: String,
    redis: Option<RedisPool>,
    stop: Option<PluginStopToken>,
    publish_timeout: Duration,
    sharded_fallback: Arc<AtomicBool>,
    local_topics: LocalTopicMap,
    next_sub_id: Arc<AtomicU64>,
}

/// 面向多 `web` + 多 `worker` 同应用跨进程协作的全副本广播总线。
/// 与 `Mesh::notify_ack` / Outbox / Task（1-of-N 消费）正交，专用于实时推送与全副本缓存失效。
#[derive(Clone)]
pub struct BroadcastBus {
    inner: Arc<BroadcastBusInner>,
}

impl fmt::Debug for BroadcastBus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BroadcastBus")
            .field("slug", &self.inner.slug)
            .field("sender_id", &self.inner.sender_hex)
            .field("distributed", &self.inner.redis.is_some())
            .field("publish_timeout", &self.inner.publish_timeout)
            .finish()
    }
}

impl BroadcastBus {
    /// 构造广播总线；`redis` 为 `None` 时自动降级为进程内 `tokio::sync::broadcast`。
    pub fn new(slug: Option<String>, redis: Option<RedisPool>) -> Self {
        let sender_id = SenderId::generate();
        let sender_hex = sender_id.to_hex();
        Self {
            inner: Arc::new(BroadcastBusInner {
                slug,
                sender_id,
                sender_hex,
                redis,
                stop: None,
                publish_timeout: DEFAULT_PUBLISH_TIMEOUT,
                sharded_fallback: Arc::new(AtomicBool::new(false)),
                local_topics: Arc::new(Mutex::new(HashMap::new())),
                next_sub_id: Arc::new(AtomicU64::new(1)),
            }),
        }
    }

    /// 构造纯进程内降级广播总线（无 Redis 依赖，适用于单机部署与单测）。
    pub fn local(slug: Option<String>) -> Self {
        Self::new(slug, None)
    }

    /// 基于现有 [`RedisPool`] 构造跨进程广播总线。
    pub fn from_pool(pool: RedisPool, slug: Option<String>) -> Self {
        Self::new(slug, Some(pool))
    }

    /// 从 [`AppCtx`] 获取总线：优先复用已装配的 [`BroadcastBus`]，否则按 [`RedisPool`] 与 `app.slug` 自动构造或降级。
    pub fn from_ctx(ctx: &AppCtx) -> Self {
        Self::from_app_state(&ctx.app_state())
    }

    /// 从 [`AppState`] 获取总线：优先复用已装配的 [`BroadcastBus`]，否则按 [`RedisPool`] 与 `app.slug` 自动构造或降级。
    pub fn from_app_state(state: &AppState) -> Self {
        if let Some(bus) = state.get::<Self>() {
            return (*bus).clone();
        }
        let slug = state
            .get::<ConfigRepository>()
            .and_then(|repo| repo.config::<AppConfig>().ok())
            .and_then(|cfg| cfg.effective_slug());
        let pool = state.get::<RedisPool>().map(|pool| (*pool).clone());
        Self::new(slug, pool)
    }

    /// 绑定进程级停机令牌；停机时自动关闭由本总线派生的全部订阅并释放 Redis 订阅连接。
    #[must_use]
    pub fn with_stop_token(self, stop: PluginStopToken) -> Self {
        self.clone_with(Some(stop), self.inner.publish_timeout)
    }

    /// 调整单次 Redis `PUBLISH`/`SPUBLISH` 超时预算。
    #[must_use]
    pub fn with_publish_timeout(self, timeout: Duration) -> Self {
        self.clone_with(self.inner.stop.clone(), timeout.max(MIN_PUBLISH_TIMEOUT))
    }

    fn clone_with(&self, stop: Option<PluginStopToken>, publish_timeout: Duration) -> Self {
        Self {
            inner: Arc::new(BroadcastBusInner {
                slug: self.inner.slug.clone(),
                sender_id: self.inner.sender_id,
                sender_hex: self.inner.sender_hex.clone(),
                redis: self.inner.redis.clone(),
                stop,
                publish_timeout,
                sharded_fallback: Arc::clone(&self.inner.sharded_fallback),
                local_topics: Arc::clone(&self.inner.local_topics),
                next_sub_id: Arc::clone(&self.inner.next_sub_id),
            }),
        }
    }

    /// 当前总线绑定的应用 slug（未配置时为 `None`，频道命名自动回退 `default`）。
    pub fn slug(&self) -> Option<&str> {
        self.inner.slug.as_deref()
    }

    /// 是否已接入 Redis 跨进程 Pub/Sub（`false` 表示本地进程内降级模式）。
    pub fn is_distributed(&self) -> bool {
        self.inner.redis.is_some()
    }

    /// 本总线实例的发送者标识（同一进程克隆共享同一 ID，用于 `skip_self` 过滤自发回环）。
    pub fn sender_id(&self) -> &str {
        &self.inner.sender_hex
    }

    /// 计算并校验指定业务主题对应的 [`BroadcastChannelName`]。
    pub fn channel_name(&self, topic: &str) -> Result<BroadcastChannelName, BroadcastError> {
        BroadcastChannelName::new(self.inner.slug.as_deref(), topic)
    }

    /// 将类型化载荷编码为 JSON 并向所有在线 `web`/`worker` 副本广播。
    pub async fn publish<T: Serialize>(
        &self,
        topic: &str,
        payload: &T,
    ) -> Result<(), BroadcastError> {
        let _ = self.channel_name(topic)?;
        let bytes = serde_json::to_vec(payload).map_err(BroadcastError::Encode)?;
        self.publish_raw(topic, bytes).await
    }

    /// 将原始字节载荷向所有在线 `web`/`worker` 副本广播；无 Redis 时投递给本进程订阅者。
    pub async fn publish_raw(&self, topic: &str, payload: Vec<u8>) -> Result<(), BroadcastError> {
        let channel = self.channel_name(topic)?;
        let Some(pool) = &self.inner.redis else {
            self.publish_local(channel.channel(), payload);
            return Ok(());
        };
        let wire = encode_envelope(self.inner.sender_id, &payload);
        let client = pool.next_connected();
        if client.is_clustered() && !self.inner.sharded_fallback.load(Ordering::Relaxed) {
            let fut = client.spublish::<i64, _, _>(
                channel.sharded_channel(),
                Value::Bytes(wire.clone().into()),
            );
            match tokio::time::timeout(self.inner.publish_timeout, fut).await {
                Ok(Ok(_)) => return Ok(()),
                Ok(Err(error)) if is_sharded_pubsub_unsupported(&error) => {
                    self.inner.sharded_fallback.store(true, Ordering::Relaxed);
                    tracing::warn!(channel = %channel, error = %error, "redis broadcast SPUBLISH unsupported, falling back to PUBLISH");
                }
                Ok(Err(error)) => return Err(BroadcastError::Redis(RedisError::from(error))),
                Err(_) => return Err(BroadcastError::Timeout),
            }
        }
        let fut = client.publish::<i64, _, _>(channel.channel(), Value::Bytes(wire.into()));
        match tokio::time::timeout(self.inner.publish_timeout, fut).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(error)) => Err(BroadcastError::Redis(RedisError::from(error))),
            Err(_) => Err(BroadcastError::Timeout),
        }
    }

    /// 订阅指定主题的类型化 JSON 广播；主题为空时返回立即关闭的订阅句柄。
    pub fn subscribe<T: DeserializeOwned>(
        &self,
        topic: &str,
        options: BroadcastSubscribeOptions,
    ) -> BroadcastSubscription<T> {
        BroadcastSubscription::from_raw(self.subscribe_raw(topic, options))
    }

    /// 校验主题并订阅类型化 JSON 广播；主题为空时返回 [`BroadcastError::InvalidTopic`]。
    pub fn try_subscribe<T: DeserializeOwned>(
        &self,
        topic: &str,
        options: BroadcastSubscribeOptions,
    ) -> Result<BroadcastSubscription<T>, BroadcastError> {
        self.try_subscribe_raw(topic, options)
            .map(BroadcastSubscription::from_raw)
    }

    /// 订阅指定主题的原始字节广播；主题为空时返回立即关闭的订阅句柄。
    pub fn subscribe_raw(
        &self,
        topic: &str,
        options: BroadcastSubscribeOptions,
    ) -> RawBroadcastSubscription {
        match self.try_subscribe_raw(topic, options) {
            Ok(sub) => sub,
            Err(error) => {
                tracing::warn!(topic = %topic, error = %error, "invalid broadcast subscribe topic, returning closed subscription");
                RawBroadcastSubscription::closed(String::new(), self.is_distributed())
            }
        }
    }

    /// 校验主题并订阅原始字节广播；主题为空时返回 [`BroadcastError::InvalidTopic`]。
    pub fn try_subscribe_raw(
        &self,
        topic: &str,
        options: BroadcastSubscribeOptions,
    ) -> Result<RawBroadcastSubscription, BroadcastError> {
        let channel = self.channel_name(topic)?;
        let (local_stop, local_rx) = watch::channel(false);
        let stop = StopMonitor::new(
            local_rx,
            self.inner.stop.clone(),
            options.stop.clone(),
            options.cancel.clone(),
        );
        if stop.is_cancelled() {
            return Ok(RawBroadcastSubscription::closed(
                channel.channel().to_owned(),
                self.is_distributed(),
            ));
        }

        let capacity = options.capacity.max(1);
        let (tx, rx) = broadcast::channel(capacity);
        let Some(pool) = &self.inner.redis else {
            let (_ready_tx, ready_rx) = watch::channel(ReadyState::Ready);
            let sub_id = self.inner.next_sub_id.fetch_add(1, Ordering::Relaxed);
            let entry = LocalSubscriber {
                id: sub_id,
                skip_self: options.skip_self,
                owner_sender: self.inner.sender_id,
                tx,
            };
            {
                let mut guard = self
                    .inner
                    .local_topics
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                guard
                    .entry(channel.channel().to_owned())
                    .or_default()
                    .push(entry);
            }
            let cleanup = LocalCleanup {
                topics: Arc::clone(&self.inner.local_topics),
                channel: channel.channel().to_owned(),
                sub_id,
            };
            return Ok(RawBroadcastSubscription::new(
                channel.channel().to_owned(),
                false,
                rx,
                ready_rx,
                stop,
                local_stop,
                Some(cleanup),
            ));
        };

        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            tracing::error!(channel = %channel, "redis broadcast subscribe requires an active tokio runtime");
            return Ok(RawBroadcastSubscription::closed(
                channel.channel().to_owned(),
                true,
            ));
        };
        let (ready_tx, ready_rx) = watch::channel(ReadyState::Pending);
        let context = SubscriberContext {
            pool: pool.clone(),
            channel: channel.clone(),
            self_sender: self.inner.sender_id,
            options,
            tx,
            ready_tx,
            stop: stop.clone(),
        };
        handle.spawn(run_redis_subscriber(context));
        Ok(RawBroadcastSubscription::new(
            channel.channel().to_owned(),
            true,
            rx,
            ready_rx,
            stop,
            local_stop,
            None,
        ))
    }

    fn publish_local(&self, channel: &str, payload: Vec<u8>) {
        let shared: Arc<[u8]> = Arc::from(payload);
        let mut guard = self
            .inner
            .local_topics
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(entries) = guard.get_mut(channel) else {
            return;
        };
        entries.retain(|entry| entry.tx.receiver_count() > 0);
        for entry in entries.iter() {
            if entry.skip_self && entry.owner_sender == self.inner.sender_id {
                continue;
            }
            let _ = entry
                .tx
                .send(RawBroadcastItem::Message(Arc::clone(&shared)));
        }
        if entries.is_empty() {
            guard.remove(channel);
        }
    }
}
