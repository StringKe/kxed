//! Redis Pub/Sub 独立订阅监管循环：断线或拓扑变更后按指数退避自动重连重订，
//! 并在重订成功后向业务侧发出 [`RawBroadcastItem::Reconnected`]。

use super::channel::BroadcastChannelName;
use super::envelope::{SenderId, decode_envelope};
use super::protocol::{
    EstablishOutcome, PubsubMode, ResubscribeOutcome, establish_or_stop, shutdown_client,
    try_resubscribe, value_to_bytes,
};
use super::stop::{StopMonitor, backoff_delay};
use super::types::{BroadcastSubscribeOptions, RawBroadcastItem, ReadyState};
use crate::redis::RedisPool;
use fred::interfaces::{ClientLike, EventInterface};
use fred::prelude::Client as RedisClient;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;

pub(super) struct SubscriberContext {
    pub(super) pool: RedisPool,
    pub(super) channel: BroadcastChannelName,
    pub(super) self_sender: SenderId,
    pub(super) options: BroadcastSubscribeOptions,
    pub(super) tx: broadcast::Sender<RawBroadcastItem>,
    pub(super) ready_tx: watch::Sender<ReadyState>,
    pub(super) stop: StopMonitor,
}

/// 运行持久 Redis Pub/Sub 订阅监管循环；除停机信号或订阅方释放外永不静默退出。
pub(super) async fn run_redis_subscriber(ctx: SubscriberContext) {
    let mut emit_reconnected = false;
    let mut attempt: u32 = 0;

    while !ctx.stop.is_cancelled() {
        let client = ctx.pool.next().clone_new();
        let clustered = client.is_clustered();
        let mut messages = client.message_rx();
        let conn_client = client.clone();
        let mut conn_task: JoinHandle<()> = tokio::spawn(async move {
            let _ = conn_client.connect().await;
        });

        let (mode, wire_channel) = match establish_or_stop(
            &client,
            &ctx.channel,
            clustered,
            ctx.options.subscribe_timeout,
            &ctx.stop,
        )
        .await
        {
            EstablishOutcome::Connected(mode, wire_channel) => (mode, wire_channel),
            EstablishOutcome::Stopped => {
                shutdown_client(client, conn_task).await;
                break;
            }
            EstablishOutcome::Failed(reason) => {
                shutdown_client(client, conn_task).await;
                emit_reconnected = true;
                attempt = attempt.saturating_add(1);
                let delay = backoff_delay(
                    ctx.options.reconnect_initial_backoff,
                    ctx.options.reconnect_max_backoff,
                    attempt,
                );
                tracing::warn!(
                    channel = %ctx.channel,
                    attempt,
                    delay_ms = delay.as_millis() as u64,
                    error = %reason,
                    "redis broadcast subscribe failed, retrying with backoff"
                );
                if wait_backoff_or_stop(delay, &ctx.stop).await {
                    break;
                }
                continue;
            }
        };

        // 首次连接与订阅完成后再监听重连与拓扑变更，避免初始建连产生虚假的 Reconnected 事件。
        let mut reconnects = client.reconnect_rx();
        let mut cluster_changes = client.cluster_change_rx();
        if emit_reconnected && ctx.tx.send(RawBroadcastItem::Reconnected).is_err() {
            shutdown_client(client, conn_task).await;
            break;
        }
        emit_reconnected = true;
        attempt = 0;
        let _ = ctx.ready_tx.send(ReadyState::Ready);

        let keep_going = drive_active_connection(
            &ctx,
            &client,
            &mut conn_task,
            &mut messages,
            &mut reconnects,
            &mut cluster_changes,
            mode,
            &wire_channel,
            clustered,
        )
        .await;
        shutdown_client(client, conn_task).await;
        if !keep_going || ctx.stop.is_cancelled() {
            break;
        }
        attempt = attempt.saturating_add(1);
        let delay = backoff_delay(
            ctx.options.reconnect_initial_backoff,
            ctx.options.reconnect_max_backoff,
            attempt,
        );
        tracing::warn!(
            channel = %ctx.channel,
            attempt,
            delay_ms = delay.as_millis() as u64,
            "redis broadcast connection closed, reconnecting"
        );
        if wait_backoff_or_stop(delay, &ctx.stop).await {
            break;
        }
    }

    let _ = ctx.ready_tx.send(ReadyState::Closed);
}

#[allow(clippy::too_many_arguments)]
async fn drive_active_connection(
    ctx: &SubscriberContext,
    client: &RedisClient,
    conn_task: &mut JoinHandle<()>,
    messages: &mut broadcast::Receiver<fred::types::Message>,
    reconnects: &mut broadcast::Receiver<fred::types::config::Server>,
    cluster_changes: &mut broadcast::Receiver<Vec<fred::types::ClusterStateChange>>,
    mode: PubsubMode,
    wire_channel: &str,
    clustered: bool,
) -> bool {
    let mut needs_resubscribe = false;
    let mut resub_attempt: u32 = 0;

    loop {
        if conn_task.is_finished() {
            return true;
        }
        let retry_delay = backoff_delay(
            ctx.options.reconnect_initial_backoff,
            ctx.options.reconnect_max_backoff,
            resub_attempt.max(1),
        );
        tokio::select! {
            biased;
            () = ctx.stop.cancelled() => return false,
            _ = &mut *conn_task => return true,
            msg = messages.recv() => match msg {
                Ok(message) => {
                    if !forward_message(ctx, &message, wire_channel) {
                        return false;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    if ctx.tx.send(RawBroadcastItem::Lagged(skipped)).is_err() {
                        return false;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => return true,
            },
            reconnected = reconnects.recv() => match reconnected {
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {
                    if !run_resubscribe(ctx, client, mode, wire_channel, &mut needs_resubscribe, &mut resub_attempt).await {
                        return false;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => return true,
            },
            changed = cluster_changes.recv(), if clustered => match changed {
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {
                    if !run_resubscribe(ctx, client, mode, wire_channel, &mut needs_resubscribe, &mut resub_attempt).await {
                        return false;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => return true,
            },
            () = tokio::time::sleep(retry_delay), if needs_resubscribe => {
                if !run_resubscribe(ctx, client, mode, wire_channel, &mut needs_resubscribe, &mut resub_attempt).await {
                    return false;
                }
            }
        }
    }
}

fn forward_message(
    ctx: &SubscriberContext,
    message: &fred::types::Message,
    wire_channel: &str,
) -> bool {
    if &*message.channel != wire_channel {
        return true;
    }
    let Some(raw) = value_to_bytes(&message.value) else {
        return true;
    };
    let (sender, payload) = decode_envelope(raw);
    if ctx.options.skip_self && sender == Some(ctx.self_sender) {
        return true;
    }
    ctx.tx
        .send(RawBroadcastItem::Message(Arc::from(payload)))
        .is_ok()
}

async fn run_resubscribe(
    ctx: &SubscriberContext,
    client: &RedisClient,
    mode: PubsubMode,
    wire_channel: &str,
    needs_resubscribe: &mut bool,
    resub_attempt: &mut u32,
) -> bool {
    // 必须先重订成功再发出 Reconnected，确保订阅方清空本地缓存后不会再漏掉新失效消息。
    match try_resubscribe(
        client,
        mode,
        wire_channel,
        ctx.options.subscribe_timeout,
        &ctx.stop,
    )
    .await
    {
        ResubscribeOutcome::Ok => {
            *needs_resubscribe = false;
            *resub_attempt = 0;
            ctx.tx.send(RawBroadcastItem::Reconnected).is_ok()
        }
        ResubscribeOutcome::Failed => {
            *needs_resubscribe = true;
            *resub_attempt = resub_attempt.saturating_add(1);
            true
        }
        ResubscribeOutcome::Stopped => false,
    }
}

async fn wait_backoff_or_stop(delay: Duration, stop: &StopMonitor) -> bool {
    tokio::select! {
        biased;
        () = stop.cancelled() => true,
        () = tokio::time::sleep(delay) => false,
    }
}
