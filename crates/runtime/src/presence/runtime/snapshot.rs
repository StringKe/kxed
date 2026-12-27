use super::{FrameRetry, PresenceRuntime, SyncFailure};
use crate::fabric::{AckError, Dest, KIND_PRESENCE_SYNC, NodeId, Reject, Uid};
use crate::presence::types::{END_ACK_DEADLINE, FRAME_RETRY_LIMIT, SyncFrame};
use bytes::Bytes;
use futures_util::stream::{self, StreamExt};
use std::time::Instant;

const MAX_SNAPSHOT_CONCURRENCY: usize = 8;

struct EncodedSnapshot {
    begin: Bytes,
    entries: Vec<Bytes>,
    end: Bytes,
}

impl PresenceRuntime {
    pub(in crate::presence) async fn send_snapshot(
        &self,
        peers: &[(NodeId, u64)],
        revision: u64,
        entries: &[(Uid, u64)],
    ) -> Vec<(NodeId, u64)> {
        if peers.is_empty() {
            return Vec::new();
        }
        let Some(snapshot) = encode_snapshot(
            self.fabric.local_id().0,
            self.fabric.local_generation(),
            revision,
            entries,
        ) else {
            return Vec::new();
        };
        let snapshot = &snapshot;
        stream::iter(peers.iter().copied())
            .map(|(peer, generation)| async move {
                match self.send_peer_snapshot(peer, snapshot).await {
                    Ok(()) => Some((peer, generation)),
                    Err(Some(reason)) => {
                        self.sync_health.record_failure(peer, generation, reason);
                        None
                    }
                    Err(None) => None,
                }
            })
            .buffer_unordered(MAX_SNAPSHOT_CONCURRENCY)
            .filter_map(|completed| async move { completed })
            .collect()
            .await
    }

    async fn send_peer_snapshot(
        &self,
        peer: NodeId,
        snapshot: &EncodedSnapshot,
    ) -> Result<(), Option<SyncFailure>> {
        self.send_sync_payload(peer, &snapshot.begin, FrameAck::Begin)
            .await?;
        for payload in &snapshot.entries {
            self.send_sync_payload(peer, payload, FrameAck::None)
                .await?;
        }
        self.send_sync_payload(peer, &snapshot.end, FrameAck::End)
            .await
    }

    /// `Err(None)` 是本机正在关闭，不算对端同步失败。
    async fn send_sync_payload(
        &self,
        peer: NodeId,
        payload: &Bytes,
        ack: FrameAck,
    ) -> Result<(), Option<SyncFailure>> {
        let started = Instant::now();
        let mut retry = FrameRetry::new(peer);
        let mut next_delay =
            || retry.next_delay(FRAME_RETRY_LIMIT.saturating_sub(started.elapsed()));
        loop {
            // `notify_waiters` 不留许可：先登记等待再检查 `closed`，否则两步之间的关闭要等满 ack 期限。
            let mut closing = std::pin::pin!(self.close_notify.notified());
            closing.as_mut().enable();
            if self.gate.is_closed() {
                return Err(None);
            }
            if ack != FrameAck::None {
                let result = tokio::select! {
                    result = self.fabric.tell_acked(
                        Dest::Node(peer),
                        KIND_PRESENCE_SYNC,
                        payload.clone(),
                        END_ACK_DEADLINE,
                    ) => result,
                    _ = closing => return Err(None),
                };
                match result {
                    Ok(()) => return Ok(()),
                    Err(AckError::Busy | AckError::PeerBusy | AckError::Overloaded)
                        if started.elapsed() < FRAME_RETRY_LIMIT =>
                    {
                        if !self.retry_delay(next_delay()).await {
                            return Err(None);
                        }
                        continue;
                    }
                    Err(AckError::NoRoute) if ack == FrameAck::End => {
                        return Err(Some(SyncFailure::Incomplete));
                    }
                    Err(error) => return Err(Some(SyncFailure::from_ack(error))),
                }
            }
            match self
                .fabric
                .tell(Dest::Node(peer), KIND_PRESENCE_SYNC, payload.clone())
            {
                Ok(()) => return Ok(()),
                Err(Reject::Busy) if started.elapsed() < FRAME_RETRY_LIMIT => {
                    if !self.retry_delay(next_delay()).await {
                        return Err(None);
                    }
                }
                Err(Reject::TooLarge) => {
                    tracing::error!(peer = %peer, "presence snapshot frame exceeds Fabric limit");
                    return Err(Some(SyncFailure::TooLarge));
                }
                Err(reject) => return Err(Some(SyncFailure::from_reject(reject))),
            }
        }
    }
}

/// 身份、时钟领先与解码失败在 Begin 的 ack 上就以 `NoRoute` 暴露，同一轮的 End 通过同样的校验，它的 `NoRoute` 只剩快照不完整或已过期。
#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameAck {
    None,
    Begin,
    End,
}

fn encode_snapshot(
    node: u128,
    generation: u64,
    revision: u64,
    entries: &[(Uid, u64)],
) -> Option<EncodedSnapshot> {
    let count = entries.len() as u64;
    let begin = encode_sync_frame(&SyncFrame::Begin {
        node,
        generation,
        revision,
        count,
    })?;
    let mut encoded_entries = Vec::with_capacity(entries.len());
    for (uid, seq) in entries {
        encoded_entries.push(encode_sync_frame(&SyncFrame::Entry {
            node,
            generation,
            revision,
            uid: uid.clone(),
            seq: *seq,
        })?);
    }
    let end = encode_sync_frame(&SyncFrame::End {
        node,
        generation,
        revision,
        count,
    })?;
    Some(EncodedSnapshot {
        begin,
        entries: encoded_entries,
        end,
    })
}

fn encode_sync_frame(frame: &SyncFrame) -> Option<Bytes> {
    match postcard::to_allocvec(frame) {
        Ok(payload) => Some(Bytes::from(payload)),
        Err(error) => {
            tracing::error!(error = %error, "presence snapshot encode failed");
            None
        }
    }
}
