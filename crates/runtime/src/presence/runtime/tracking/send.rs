use super::Tracking;
use crate::fabric::{Dest, NodeId, Reject, TopicId, KIND_PRESENCE_SYNC};
use crate::presence::runtime::{FrameRetry, PresenceRuntime};
use crate::presence::tracking::{TopicFrame, Tracked, ENTRIES_BYTE_BUDGET};
use crate::presence::types::{SyncFrame, FRAME_RETRY_LIMIT, PRESENCE_TOPIC};
use bytes::Bytes;
use futures_util::stream::{self, StreamExt as _};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// 摘要间隔：漏投的尾部变更最迟在这么久之后被对端发现。
pub(crate) const DIGEST_INTERVAL: Duration = Duration::from_secs(1);
const SNAPSHOT_SEND_CONCURRENCY: usize = 8;

impl PresenceRuntime {
    /// 每个 reconcile tick 调用：发摘要与快照请求，并向需要的对端发本机跟踪表的整份快照。
    pub(in crate::presence::runtime) async fn sync_tracking(&self, live: &HashMap<NodeId, u64>) {
        let local = self.fabric.local_id();
        let (requests, due, snapshot) = {
            let mut guard = self.tracking.lock();
            let tracking = &mut *guard;
            self.publish_digest(tracking, Instant::now());
            let requests: Vec<NodeId> = tracking.requests.drain().collect();
            let mut due: Vec<NodeId> = tracking.snapshot_due.drain().collect();
            if std::mem::take(&mut tracking.resend_all) {
                due = live.keys().copied().filter(|node| *node != local).collect();
            }
            let snapshot =
                (!due.is_empty()).then(|| (tracking.version, tracking.table.owned_items(local)));
            (requests, due, snapshot)
        };
        self.send_requests(&requests);
        let Some((version, items)) = snapshot else {
            return;
        };
        let peers: Vec<NodeId> = due
            .into_iter()
            .filter(|peer| live.contains_key(peer))
            .collect();
        if peers.is_empty() {
            return;
        }
        let Some(encoded) = encode_snapshot_frames(
            self.fabric.local_id().0,
            self.fabric.local_generation(),
            version,
            &items,
        ) else {
            return;
        };
        let frames = encoded.as_slice();
        stream::iter(peers)
            .for_each_concurrent(SNAPSHOT_SEND_CONCURRENCY, |peer| async move {
                self.send_encoded_snapshot(peer, frames).await;
            })
            .await;
    }

    /// 摘要与增量同在跟踪锁内入队，对端收到摘要时此前的增量都已到达，序号对不上就是漏投。
    fn publish_digest(&self, tracking: &mut Tracking, now: Instant) {
        let fresh = tracking
            .digest_at
            .is_some_and(|at| now.saturating_duration_since(at) < DIGEST_INTERVAL);
        if tracking.version == 0 || fresh {
            return;
        }
        tracking.digest_at = Some(now);
        let frame = TopicFrame::Digest {
            node: self.fabric.local_id().0,
            generation: self.fabric.local_generation(),
            version: tracking.version,
        };
        if let Ok(payload) = postcard::to_allocvec(&SyncFrame::Topic(frame)) {
            let topic = TopicId(Bytes::from_static(PRESENCE_TOPIC));
            let _ = self
                .fabric
                .tell_topic_missed(topic, KIND_PRESENCE_SYNC, Bytes::from(payload));
        }
    }

    /// 请求没发出去时副本保持未同步，`REQUEST_RETRY` 之后再请求。
    fn send_requests(&self, owners: &[NodeId]) {
        if owners.is_empty() {
            return;
        }
        let frame = TopicFrame::Request {
            node: self.fabric.local_id().0,
            generation: self.fabric.local_generation(),
        };
        let Ok(payload) = postcard::to_allocvec(&SyncFrame::Topic(frame)) else {
            return;
        };
        let payload = Bytes::from(payload);
        for owner in owners {
            let _ = self
                .fabric
                .tell(Dest::Node(*owner), KIND_PRESENCE_SYNC, payload.clone());
        }
    }

    /// 中途失败就放弃这一轮：对端缺 `End` 时保持未同步，过 `REQUEST_RETRY` 再请求。
    async fn send_encoded_snapshot(&self, peer: NodeId, frames: &[Bytes]) {
        for payload in frames {
            if !self.send_tracking_frame(peer, payload.clone()).await {
                return;
            }
        }
    }

    async fn send_tracking_frame(&self, peer: NodeId, payload: Bytes) -> bool {
        let started = Instant::now();
        let mut retry = FrameRetry::new(peer);
        loop {
            if self.gate.is_closed() {
                return false;
            }
            match self
                .fabric
                .tell(Dest::Node(peer), KIND_PRESENCE_SYNC, payload.clone())
            {
                Ok(()) => return true,
                Err(Reject::Busy) if started.elapsed() < FRAME_RETRY_LIMIT => {
                    let delay =
                        retry.next_delay(FRAME_RETRY_LIMIT.saturating_sub(started.elapsed()));
                    if !self.retry_delay(delay).await {
                        return false;
                    }
                }
                Err(_) => return false,
            }
        }
    }
}

/// `Begin`、按单帧字节预算切分的若干 `Entries` 与 `End`；条目为空时只有首尾两帧。
pub(crate) fn snapshot_frames(
    node: u128,
    generation: u64,
    version: u64,
    items: &[Tracked],
) -> Vec<TopicFrame> {
    let count = items.len() as u64;
    let mut frames = vec![TopicFrame::Begin {
        node,
        generation,
        version,
        count,
    }];
    let mut chunk = Vec::new();
    let mut bytes = 0;
    for item in items {
        if !chunk.is_empty() && bytes + item.wire_cost() > ENTRIES_BYTE_BUDGET {
            frames.push(TopicFrame::Entries {
                node,
                generation,
                version,
                items: std::mem::take(&mut chunk),
            });
            bytes = 0;
        }
        bytes += item.wire_cost();
        chunk.push(item.clone());
    }
    if !chunk.is_empty() {
        frames.push(TopicFrame::Entries {
            node,
            generation,
            version,
            items: chunk,
        });
    }
    frames.push(TopicFrame::End {
        node,
        generation,
        version,
        count,
    });
    frames
}

/// 一次性将整份快照帧预编码为 `Vec<Bytes>`，供多对端零拷贝共享发送。
pub(crate) fn encode_snapshot_frames(
    node: u128,
    generation: u64,
    version: u64,
    items: &[Tracked],
) -> Option<Vec<Bytes>> {
    snapshot_frames(node, generation, version, items)
        .into_iter()
        .map(|frame| {
            postcard::to_allocvec(&SyncFrame::Topic(frame))
                .ok()
                .map(Bytes::from)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::encode_snapshot_frames;
    use crate::presence::tracking::TopicFrame;
    use crate::presence::types::SyncFrame;

    #[test]
    fn encode_snapshot_frames_round_trips_empty_snapshot() {
        let frames = encode_snapshot_frames(7, 2, 11, &[]).expect("encoded");
        assert_eq!(frames.len(), 2);
        let first: SyncFrame = postcard::from_bytes(&frames[0]).expect("begin");
        let last: SyncFrame = postcard::from_bytes(&frames[1]).expect("end");
        assert!(matches!(
            first,
            SyncFrame::Topic(TopicFrame::Begin {
                node: 7,
                generation: 2,
                version: 11,
                count: 0
            })
        ));
        assert!(matches!(
            last,
            SyncFrame::Topic(TopicFrame::End {
                node: 7,
                generation: 2,
                version: 11,
                count: 0
            })
        ));
    }
}
