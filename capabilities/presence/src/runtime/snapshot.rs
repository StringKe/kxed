use super::{FrameRetry, PresenceRuntime, SyncFailure};
use crate::types::{SyncFrame, END_ACK_DEADLINE, FRAME_RETRY_LIMIT};
use bytes::Bytes;
use futures_util::stream::{FuturesUnordered, StreamExt};
use kxed_fabric::{AckError, Dest, NodeId, Reject, Uid, KIND_PRESENCE_SYNC};
use std::sync::atomic::Ordering;
use std::time::Instant;

impl PresenceRuntime {
    pub(super) async fn send_snapshot(
        &self,
        peers: &[(NodeId, u64)],
        revision: u64,
        entries: &[(Uid, u64)],
    ) -> Vec<(NodeId, u64)> {
        let node = self.fabric.local_id().0;
        let generation = self.fabric.local_generation();
        let count = entries.len() as u64;
        let Some(begin) = encode_sync_frame(&SyncFrame::Begin {
            node,
            generation,
            revision,
            count,
        }) else {
            return Vec::new();
        };
        let mut active = peers.to_vec();
        let mut scratch = Vec::with_capacity(peers.len());
        self.retain_sync_peers(&mut active, &mut scratch, &begin, FrameAck::Begin)
            .await;
        for (uid, seq) in entries {
            if active.is_empty() {
                return active;
            }
            let Some(payload) = encode_sync_frame(&SyncFrame::Entry {
                node,
                generation,
                revision,
                uid: uid.clone(),
                seq: *seq,
            }) else {
                return Vec::new();
            };
            self.retain_sync_peers(&mut active, &mut scratch, &payload, FrameAck::None)
                .await;
        }
        let Some(end) = encode_sync_frame(&SyncFrame::End {
            node,
            generation,
            revision,
            count,
        }) else {
            return Vec::new();
        };
        self.retain_sync_peers(&mut active, &mut scratch, &end, FrameAck::End)
            .await;
        active
    }

    async fn retain_sync_peers(
        &self,
        peers: &mut Vec<(NodeId, u64)>,
        scratch: &mut Vec<(NodeId, u64)>,
        payload: &Bytes,
        ack: FrameAck,
    ) {
        scratch.clear();
        let mut sends = FuturesUnordered::new();
        for (peer, generation) in peers.drain(..) {
            sends.push(async move {
                let sent = self.send_sync_payload(peer, payload, ack).await;
                (peer, generation, sent)
            });
        }
        while let Some((peer, generation, sent)) = sends.next().await {
            match sent {
                Ok(()) => scratch.push((peer, generation)),
                Err(Some(reason)) => self.sync_health.record_failure(peer, generation, reason),
                Err(None) => {}
            }
        }
        std::mem::swap(peers, scratch);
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
            if self.closed.load(Ordering::Acquire) {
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
                        return Err(Some(SyncFailure::Incomplete))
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

/// 身份、时钟领先与解码失败在 Begin 的 ack 上就以 `NoRoute` 暴露，
/// 同一轮的 End 通过同样的校验，它的 `NoRoute` 只剩快照不完整或已过期。
#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameAck {
    None,
    Begin,
    End,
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
