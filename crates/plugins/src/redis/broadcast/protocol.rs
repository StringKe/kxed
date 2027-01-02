//! Redis Pub/Sub 协议适配：Cluster `SSUBSCRIBE`/`SPUBLISH` 探测与回退、重订、值解码与连接收尾。

use super::channel::BroadcastChannelName;
use super::stop::StopMonitor;
use fred::interfaces::{ClientLike, PubsubInterface};
use fred::prelude::Client as RedisClient;
use fred::types::Value;
use std::time::Duration;
use tokio::task::JoinHandle;

const QUIT_TIMEOUT: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PubsubMode {
    Legacy,
    Sharded,
}

pub(super) enum EstablishOutcome {
    Connected(PubsubMode, String),
    Failed(String),
    Stopped,
}

pub(super) enum ResubscribeOutcome {
    Ok,
    Failed,
    Stopped,
}

/// 判定服务端是否不支持 Redis 7+/Valkey Sharded Pub/Sub（`SPUBLISH`/`SSUBSCRIBE`）。
pub(super) fn is_sharded_pubsub_unsupported(error: &fred::error::Error) -> bool {
    let details = error.details().to_ascii_lowercase();
    details.contains("unknown command")
        || details.contains("not supported")
        || details.contains("unsupported")
}

pub(super) async fn establish_or_stop(
    client: &RedisClient,
    channel: &BroadcastChannelName,
    clustered: bool,
    timeout: Duration,
    stop: &StopMonitor,
) -> EstablishOutcome {
    let call = Box::pin(establish_subscription(client, channel, clustered));
    tokio::select! {
        biased;
        () = stop.cancelled() => EstablishOutcome::Stopped,
        outcome = tokio::time::timeout(timeout, call) => match outcome {
            Ok(Ok((mode, wire))) => EstablishOutcome::Connected(mode, wire),
            Ok(Err(error)) => EstablishOutcome::Failed(error.to_string()),
            Err(_) => EstablishOutcome::Failed(format!("timed out after {} ms", timeout.as_millis())),
        }
    }
}

async fn establish_subscription(
    client: &RedisClient,
    channel: &BroadcastChannelName,
    clustered: bool,
) -> Result<(PubsubMode, String), fred::error::Error> {
    client.wait_for_connect().await?;
    if !clustered {
        client.subscribe(channel.channel()).await?;
        return Ok((PubsubMode::Legacy, channel.channel().to_owned()));
    }
    match client.ssubscribe(channel.sharded_channel()).await {
        Ok(()) => Ok((PubsubMode::Sharded, channel.sharded_channel().to_owned())),
        Err(error) if is_sharded_pubsub_unsupported(&error) => {
            tracing::warn!(channel = %channel, error = %error, "redis broadcast SSUBSCRIBE unsupported, falling back to SUBSCRIBE");
            client.subscribe(channel.channel()).await?;
            Ok((PubsubMode::Legacy, channel.channel().to_owned()))
        }
        Err(error) => Err(error),
    }
}

pub(super) async fn try_resubscribe(
    client: &RedisClient,
    mode: PubsubMode,
    wire_channel: &str,
    timeout: Duration,
    stop: &StopMonitor,
) -> ResubscribeOutcome {
    let call = Box::pin(async {
        match mode {
            PubsubMode::Sharded => client.ssubscribe(wire_channel).await,
            PubsubMode::Legacy => client.subscribe(wire_channel).await,
        }
    });
    tokio::select! {
        biased;
        () = stop.cancelled() => ResubscribeOutcome::Stopped,
        outcome = tokio::time::timeout(timeout, call) => match outcome {
            Ok(Ok(())) => ResubscribeOutcome::Ok,
            Ok(Err(error)) => {
                tracing::warn!(channel = %wire_channel, mode = ?mode, error = %error, "redis broadcast resubscribe failed");
                ResubscribeOutcome::Failed
            }
            Err(_) => {
                tracing::warn!(channel = %wire_channel, mode = ?mode, timeout_ms = timeout.as_millis() as u64, "redis broadcast resubscribe timed out");
                ResubscribeOutcome::Failed
            }
        }
    }
}

pub(super) async fn shutdown_client(client: RedisClient, conn_task: JoinHandle<()>) {
    if client.is_connected() {
        let _ = tokio::time::timeout(QUIT_TIMEOUT, client.quit()).await;
    }
    conn_task.abort();
}

pub(super) fn value_to_bytes(value: &Value) -> Option<&[u8]> {
    match value {
        Value::Bytes(bytes) => Some(bytes.as_ref()),
        Value::String(text) => Some(text.as_bytes()),
        _ => None,
    }
}
