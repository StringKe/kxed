//! 跨进程 Redis Pub/Sub 唤醒订阅器：使用独立克隆连接，避免进入 pubsub 态污染业务命令池。

use super::{is_sharded_pubsub_unsupported, sharded_channel_name};
use crate::redis::RedisPool;
use fred::interfaces::{ClientLike, EventInterface, PubsubInterface};
use fred::prelude::Client as RedisClient;
use fred::types::{ClusterStateChange, Message};
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

const DEFAULT_SUBSCRIBE_TIMEOUT: Duration = Duration::from_secs(5);
const RESUBSCRIBE_RETRY_DELAY: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PubsubMode {
    Legacy,
    Sharded,
}

/// 跨进程 Redis Pub/Sub 唤醒订阅器：使用独立克隆连接，避免进入 pubsub 态污染业务命令池。
pub struct RedisWakeupSubscriber {
    pub(super) channel: String,
    pub(super) active: Option<ActiveSubscription>,
}

pub(super) struct ActiveSubscription {
    pub(super) client: RedisClient,
    pub(super) conn_task: JoinHandle<()>,
    pub(super) messages: broadcast::Receiver<Message>,
    pub(super) reconnects: broadcast::Receiver<fred::types::config::Server>,
    pub(super) cluster_changes: broadcast::Receiver<Vec<ClusterStateChange>>,
    pub(super) mode: PubsubMode,
    pub(super) wire_channel: String,
    pub(super) clustered: bool,
    pub(super) needs_resubscribe: bool,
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

    /// 等待下一次跨进程唤醒信号；断线重连或拓扑变更后自动重订并补扫，通道失效时挂起交由轮询兜底。
    pub async fn wait(&mut self) {
        if self.recv_event().await.is_none() {
            std::future::pending::<()>().await;
        }
    }

    /// 等待一次订阅事件或重连补扫；返回 `None` 表示底层订阅已失效（外层可按需重建订阅或仅靠轮询兜底）。
    pub async fn recv_event(&mut self) -> Option<()> {
        loop {
            let sub = self.active.as_mut()?;
            if sub.conn_task.is_finished() {
                self.disable_in_place();
                return None;
            }
            let needs_retry = sub.needs_resubscribe;
            let clustered = sub.clustered;
            tokio::select! {
                _ = &mut sub.conn_task => {
                    self.disable_in_place();
                    return None;
                }
                msg = sub.messages.recv() => match msg {
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => return Some(()),
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                reconnected = sub.reconnects.recv() => match reconnected {
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {
                        sub.needs_resubscribe = !sub.try_resubscribe().await;
                        return Some(());
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                changed = sub.cluster_changes.recv(), if clustered => match changed {
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {
                        sub.needs_resubscribe = !sub.try_resubscribe().await;
                        return Some(());
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                () = tokio::time::sleep(RESUBSCRIBE_RETRY_DELAY), if needs_retry => {
                    if sub.try_resubscribe().await {
                        sub.needs_resubscribe = false;
                        return Some(());
                    }
                }
            }
        }
        self.disable_in_place();
        None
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
