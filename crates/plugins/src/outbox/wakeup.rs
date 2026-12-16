//! 跨进程 Redis Pub/Sub Outbox 唤醒器（开启 `redis` feature 可用）：
//! 发布侧 `RedisWakeupBus` 同步触发本进程 `Notify` 并尽力 `PUBLISH`（带短超时，失败降级不阻断业务）；
//! 订阅侧 `RedisWakeupSubscriber` 经独立连接订阅，断线重连后自动重新订阅并触发一次补扫，通道断开自动降级到外层轮询。

use crate::redis::RedisPool;
use fred::interfaces::{ClientLike, EventInterface, PubsubInterface};
use fred::prelude::Client as RedisClient;
use fred::types::Message;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, Notify};
use tokio::task::JoinHandle;

const DEFAULT_PUBLISH_TIMEOUT: Duration = Duration::from_millis(500);
const DEFAULT_SUBSCRIBE_TIMEOUT: Duration = Duration::from_secs(5);

/// 跨进程 Outbox 唤醒发布总线：同时持有进程内 `Notify` 与可选 `RedisPool`。
#[derive(Clone)]
pub struct RedisWakeupBus {
    channel: String,
    local: Arc<Notify>,
    redis: Option<RedisPool>,
    publish_timeout: Duration,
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
        Self {
            channel: channel.into(),
            local: Arc::new(Notify::new()),
            redis,
            publish_timeout: DEFAULT_PUBLISH_TIMEOUT,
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

    /// 立即唤醒本进程，并尽力向 Redis 频道发布跨进程唤醒信号；超时或失败只记降级告警，不阻断调用方。
    pub async fn notify(&self) {
        self.local.notify_one();
        let Some(pool) = &self.redis else {
            return;
        };
        let publish = pool.next().publish::<i64, _, _>(self.channel.as_str(), "1");
        match tokio::time::timeout(self.publish_timeout, publish).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                tracing::warn!(
                    channel = %self.channel,
                    error = %error,
                    "outbox redis wakeup publish failed, falling back to poll"
                );
            }
            Err(_) => {
                tracing::warn!(
                    channel = %self.channel,
                    timeout_ms = self.publish_timeout.as_millis() as u64,
                    "outbox redis wakeup publish timed out, falling back to poll"
                );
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
}

impl RedisWakeupSubscriber {
    /// 创建一个未连接（降级静默）的占位订阅器，便于无 Redis 配置时统一控制流。
    pub fn disabled(channel: impl Into<String>) -> Self {
        Self {
            channel: channel.into(),
            active: None,
        }
    }

    /// 从现有 [`RedisPool`] 克隆独立连接并订阅唤醒频道；连接或订阅失败时自动降级为静默态，不阻断 Worker 启动。
    pub async fn connect(pool: &RedisPool, channel: impl Into<String>) -> Self {
        let channel = channel.into();
        let client = pool.next().clone_new();
        let messages = client.message_rx();
        let reconnects = client.reconnect_rx();
        let conn_client = client.clone();
        let conn_task = tokio::spawn(async move {
            let _ = conn_client.connect().await;
        });
        let subscribed = tokio::time::timeout(DEFAULT_SUBSCRIBE_TIMEOUT, async {
            client.wait_for_connect().await?;
            client.subscribe(channel.as_str()).await?;
            Ok::<(), fred::error::Error>(())
        })
        .await;
        match subscribed {
            Ok(Ok(())) => Self {
                channel,
                active: Some(ActiveSubscription {
                    client,
                    conn_task,
                    messages,
                    reconnects,
                }),
            },
            Ok(Err(error)) => {
                tracing::warn!(
                    channel = %channel,
                    error = %error,
                    "outbox redis wakeup subscribe failed, falling back to poll"
                );
                conn_task.abort();
                Self {
                    channel,
                    active: None,
                }
            }
            Err(_) => {
                tracing::warn!(
                    channel = %channel,
                    "outbox redis wakeup subscribe timed out, falling back to poll"
                );
                conn_task.abort();
                Self {
                    channel,
                    active: None,
                }
            }
        }
    }

    /// 当前是否处于活跃订阅态（`false` 表示已降级为纯轮询）。
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn channel(&self) -> &str {
        &self.channel
    }

    /// 等待下一次跨进程唤醒信号；断线重连后会自动重新订阅并触发一次补扫。
    /// 若已降级或底层订阅通道关闭，将持续挂起把调度权交给外层 `poll_interval` 兜底。
    pub async fn wait(&mut self) {
        if self.recv_event().await.is_none() {
            std::future::pending::<()>().await;
        }
    }

    /// 等待一次订阅事件或重连补扫；返回 `None` 表示底层订阅已失效（外层可按需重建订阅或仅靠轮询兜底）。
    pub async fn recv_event(&mut self) -> Option<()> {
        let sub = self.active.as_mut()?;
        let channel = self.channel.as_str();
        tokio::select! {
            msg = sub.messages.recv() => match msg {
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => Some(()),
                Err(broadcast::error::RecvError::Closed) => {
                    self.disable_in_place();
                    None
                }
            },
            reconnected = sub.reconnects.recv() => match reconnected {
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {
                    match tokio::time::timeout(
                        DEFAULT_SUBSCRIBE_TIMEOUT,
                        sub.client.subscribe(channel),
                    ).await {
                        Ok(Ok(())) => Some(()),
                        Ok(Err(error)) => {
                            tracing::warn!(
                                channel = %channel,
                                error = %error,
                                "outbox redis wakeup resubscribe failed"
                            );
                            self.disable_in_place();
                            None
                        }
                        Err(_) => {
                            tracing::warn!(
                                channel = %channel,
                                "outbox redis wakeup resubscribe timed out"
                            );
                            self.disable_in_place();
                            None
                        }
                    }
                }
                Err(broadcast::error::RecvError::Closed) => {
                    self.disable_in_place();
                    None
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
mod tests {
    use super::{RedisWakeupBus, RedisWakeupSubscriber};
    use fred::prelude::{ClientLike, Config, Pool};
    use std::time::Duration;

    #[tokio::test]
    async fn disabled_subscriber_and_local_only_bus_work_without_redis() {
        let bus = RedisWakeupBus::new("kxed:test:local", None);
        let notified = bus.local_notifier();
        let waiter = tokio::spawn(async move {
            notified.notified().await;
        });
        tokio::task::yield_now().await;
        bus.notify().await;
        tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("local notify should wake waiter")
            .unwrap();

        let mut sub = RedisWakeupSubscriber::disabled("kxed:test:local");
        assert!(!sub.is_active());
        assert!(sub.recv_event().await.is_none());
    }

    #[tokio::test]
    #[ignore = "requires local Redis on 127.0.0.1:6379 (or KXED_TEST_REDIS_URL)"]
    async fn real_redis_pubsub_wakes_subscriber_across_connections() {
        let url = std::env::var("KXED_TEST_REDIS_URL")
            .unwrap_or_else(|_| "redis://127.0.0.1:6379".to_owned());
        let config = Config::from_url(&url).expect("valid redis url");
        let pool = Pool::new(config, None, None, None, 2).expect("build redis pool");
        let conn = pool.connect();
        pool.wait_for_connect().await.expect("connect local redis");

        let channel = format!("kxed:outbox:wakeup:test:{}", std::process::id());
        let mut sub = RedisWakeupSubscriber::connect(&pool, channel.clone()).await;
        assert!(sub.is_active(), "subscriber must be active on live redis");

        let bus = RedisWakeupBus::new(channel, Some(pool.clone()));
        let recv_task = tokio::spawn(async move {
            let woke = sub.recv_event().await.is_some();
            sub.close().await;
            woke
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        bus.notify().await;

        let woke = tokio::time::timeout(Duration::from_secs(3), recv_task)
            .await
            .expect("redis pubsub should wake subscriber within 3s")
            .unwrap();
        assert!(woke);

        let _ = pool.quit().await;
        conn.abort();
    }
}
