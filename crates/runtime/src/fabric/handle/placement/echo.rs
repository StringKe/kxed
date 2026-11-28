//! 放置探针的时钟回显：新鲜度记账取本机发出、被对端回显的时钟戳，而不是探针到达的时刻。
//! 对端采样指纹一定晚于它收到这枚时钟戳，发送队列、内核缓冲、重传与接收端积压造成的迟到只会让记账时刻偏早，过时指纹探针因此不会因为晚到而被当作新鲜。

use crate::fabric::handle::MembershipProjection;
use crate::fabric::types::{NodeId, PLACEMENT_PROBE_PAYLOAD};
use bytes::Bytes;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::Instant;

/// 一帧放置探针：发送方指纹、发送方时钟戳，以及发送方最近一次从接收方收到的时钟戳（0 表示还没有）。
pub(crate) struct ProbeFrame {
    pub(crate) digest: u64,
    pub(crate) stamp: u64,
    pub(crate) echo: u64,
}

impl ProbeFrame {
    pub(crate) fn encode(&self) -> Bytes {
        let mut payload = [0u8; PLACEMENT_PROBE_PAYLOAD];
        payload[..8].copy_from_slice(&self.digest.to_le_bytes());
        payload[8..16].copy_from_slice(&self.stamp.to_le_bytes());
        payload[16..].copy_from_slice(&self.echo.to_le_bytes());
        Bytes::copy_from_slice(&payload)
    }

    pub(super) fn decode(payload: &[u8]) -> Option<Self> {
        let payload = <[u8; PLACEMENT_PROBE_PAYLOAD]>::try_from(payload).ok()?;
        let word = |at: usize| u64::from_le_bytes(payload[at..at + 8].try_into().expect("8 bytes"));
        Some(Self {
            digest: word(0),
            stamp: word(8),
            echo: word(16),
        })
    }
}

/// 本进程的探针时钟与每个对端最近发来的时钟戳。戳是距 `origin` 的纳秒数加一，0 留给「没有回显」；
/// 对端的戳按 generation 保存，重启后的进程不会匹配低代次进程时钟的回显。
pub(super) struct ProbeClock {
    origin: Instant,
    heard: Mutex<HashMap<NodeId, (u64, u64)>>,
}

impl Default for ProbeClock {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            heard: Mutex::default(),
        }
    }
}

impl ProbeClock {
    pub(super) fn stamp(&self, at: Instant) -> u64 {
        let nanos = at.saturating_duration_since(self.origin).as_nanos();
        u64::try_from(nanos).unwrap_or(u64::MAX - 1) + 1
    }

    /// 回显的戳对应的本机时刻；0 与晚于 `now` 的戳都不是本进程发出的，不能证明任何新鲜度。
    pub(super) fn resolve(&self, echo: u64, now: Instant) -> Option<Instant> {
        let at = self.origin + Duration::from_nanos(echo.checked_sub(1)?);
        (at <= now).then_some(at)
    }

    pub(super) fn heard(&self, node: NodeId, generation: u64, stamp: u64) {
        self.heard.lock().insert(node, (generation, stamp));
    }

    pub(super) fn echo_for(&self, node: NodeId, generation: u64) -> u64 {
        self.heard
            .lock()
            .get(&node)
            .filter(|(heard_generation, _)| *heard_generation == generation)
            .map_or(0, |(_, stamp)| *stamp)
    }

    pub(super) fn retain_members(&self, members: &MembershipProjection) {
        self.heard.lock().retain(|node, (generation, _)| {
            members
                .get(node)
                .is_some_and(|peer| peer.generation == *generation)
        });
    }
}
