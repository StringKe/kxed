//! 可取消的 Redis Streams 阻塞读取：停领时通过 `CLIENT UNBLOCK TIMEOUT` 解除服务端阻塞读。

use super::codec::{RedisStreamEntry, parse_xreadgroup_value};
use crate::redis::fred::clients::Client as RedisClient;
use crate::redis::fred::interfaces::ClientInterface;
use crate::redis::fred::prelude::StreamsInterface;
use crate::redis::fred::types::streams::XID;
use crate::redis::fred::types::{ClientUnblockFlag, Value as RedisValue};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub(super) struct UnblockOnDrop {
    client: Option<RedisClient>,
}

impl UnblockOnDrop {
    pub(super) fn new(client: RedisClient) -> Self {
        Self {
            client: Some(client),
        }
    }

    pub(super) fn disarm(&mut self) {
        self.client = None;
    }
}

impl Drop for UnblockOnDrop {
    fn drop(&mut self) {
        if let Some(client) = self.client.take()
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            handle.spawn(async move {
                let _ = client.unblock_self(Some(ClientUnblockFlag::Timeout)).await;
            });
        }
    }
}

pub(super) async fn xreadgroup_blocking(
    client: RedisClient,
    stream_key: &str,
    group: &str,
    consumer: &str,
    count: usize,
    block_duration: Duration,
    cancel: CancellationToken,
) -> Result<Vec<RedisStreamEntry>, String> {
    let block_ms = block_duration.as_millis().max(1) as u64;
    let mut guard = UnblockOnDrop::new(client.clone());
    let mut read = Box::pin(client.xreadgroup::<RedisValue, _, _, _, _>(
        group,
        consumer,
        Some(count as u64),
        Some(block_ms),
        false,
        stream_key,
        XID::NewInGroup,
    ));
    let ready = tokio::select! {
        biased;
        res = &mut read => Some(res),
        () = cancel.cancelled() => None,
    };
    if let Some(res) = ready {
        guard.disarm();
        return res
            .map_err(|error| error.to_string())
            .and_then(parse_xreadgroup_value);
    }
    let deadline = tokio::time::Instant::now() + block_duration.min(Duration::from_millis(500));
    loop {
        let _ = client.unblock_self(Some(ClientUnblockFlag::Timeout)).await;
        let retry_at = (tokio::time::Instant::now() + Duration::from_millis(15)).min(deadline);
        tokio::select! {
            biased;
            res = &mut read => {
                guard.disarm();
                return res
                    .map_err(|error| error.to_string())
                    .and_then(parse_xreadgroup_value);
            }
            () = tokio::time::sleep_until(retry_at) => {
                if tokio::time::Instant::now() >= deadline {
                    return Ok(Vec::new());
                }
            }
        }
    }
}
