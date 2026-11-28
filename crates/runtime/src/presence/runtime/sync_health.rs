use super::PresenceRuntime;
use crate::fabric::{AckError, NodeId, Reject};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SyncFailure {
    Busy,
    Overloaded,
    Timeout,
    PeerDead,
    Closed,
    NoRoute,
    TooLarge,
    Interrupted,
    Encode,
    Incomplete,
}

impl SyncFailure {
    const ALL: [Self; 10] = [
        Self::Busy,
        Self::Overloaded,
        Self::Timeout,
        Self::PeerDead,
        Self::Closed,
        Self::NoRoute,
        Self::TooLarge,
        Self::Interrupted,
        Self::Encode,
        Self::Incomplete,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Busy => "busy",
            Self::Overloaded => "overloaded",
            Self::Timeout => "timeout",
            Self::PeerDead => "peer_dead",
            Self::Closed => "closed",
            Self::NoRoute => "no_route",
            Self::TooLarge => "too_large",
            Self::Interrupted => "interrupted",
            Self::Encode => "encode",
            Self::Incomplete => "incomplete",
        }
    }

    pub(super) fn from_reject(reject: Reject) -> Self {
        match reject {
            Reject::Busy => Self::Busy,
            Reject::Closed => Self::Closed,
            Reject::PeerDead => Self::PeerDead,
            Reject::NoRoute => Self::NoRoute,
            Reject::TooLarge => Self::TooLarge,
            Reject::Encode => Self::Encode,
            _ => Self::Closed,
        }
    }

    pub(super) fn from_ack(error: AckError) -> Self {
        match error {
            AckError::Busy | AckError::PeerBusy => Self::Busy,
            AckError::Overloaded => Self::Overloaded,
            AckError::Timeout => Self::Timeout,
            AckError::PeerDead => Self::PeerDead,
            AckError::Closed => Self::Closed,
            AckError::NoRoute => Self::NoRoute,
            AckError::TooLarge => Self::TooLarge,
            AckError::Interrupted => Self::Interrupted,
        }
    }
}

/// 对端 Presence 帧的种类，解码拒绝按它分开计数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PeerFrame {
    Put,
    Evict,
    Sync,
}

impl PeerFrame {
    const ALL: [Self; 3] = [Self::Put, Self::Evict, Self::Sync];

    fn label(self) -> &'static str {
        match self {
            Self::Put => "put",
            Self::Evict => "evict",
            Self::Sync => "sync",
        }
    }
}

impl PresenceRuntime {
    /// fabric 的 tell 计数不区分 Presence 流量，对账是否收敛只能从这里看。
    pub fn render_metrics(&self) -> String {
        let mut output = String::new();
        self.sync_health.render(&mut output);
        output
    }
}

#[derive(Default)]
pub(super) struct SyncHealth {
    failures: [AtomicU64; SyncFailure::ALL.len()],
    completes: AtomicU64,
    final_snapshot_abandons: AtomicU64,
    resync_requests: AtomicU64,
    sequence_ahead_rejects: AtomicU64,
    clock_rebases: AtomicU64,
    delivery_misses: AtomicU64,
    decode_rejects: [AtomicU64; PeerFrame::ALL.len()],
    missed_log: Mutex<Option<(Instant, u64)>>,
    failing: Mutex<HashMap<NodeId, u64>>,
}

/// 漏投告警的最小间隔；期间的漏投只计数。
const MISSED_LOG_WINDOW: Duration = Duration::from_secs(10);

impl SyncHealth {
    pub(super) fn record_final_snapshot_abandon(&self) {
        self.final_snapshot_abandons.fetch_add(1, Ordering::Relaxed);
    }
    /// 记录一次广播漏掉 `count` 个对端（被拒时记 1）。Fabric 不可用时每次 bind、unbind 与 evict 都会漏投，逐条告警会淹没日志；放行时返回被压下的告警条数。
    pub(super) fn record_delivery_miss(&self, count: u64) -> Option<u64> {
        self.delivery_misses.fetch_add(count, Ordering::Relaxed);
        let now = Instant::now();
        let mut window = self.missed_log.lock();
        match window.as_mut() {
            Some((since, suppressed)) if now.duration_since(*since) < MISSED_LOG_WINDOW => {
                *suppressed += 1;
                None
            }
            Some((since, suppressed)) => {
                *since = now;
                Some(std::mem::take(suppressed))
            }
            None => {
                *window = Some((now, 0));
                Some(0)
            }
        }
    }

    /// 失败的对端按自己的退避（上限 5s）重试，只在转入失败时告警，持续失败不逐次写日志。
    pub(super) fn record_failure(&self, peer: NodeId, generation: u64, reason: SyncFailure) {
        let first = self.failing.lock().insert(peer, generation).is_none();
        self.failures[reason as usize].fetch_add(1, Ordering::Relaxed);
        if first {
            tracing::warn!(peer = %peer, reason = reason.label(), "presence snapshot sync to peer failed; retrying with per-peer backoff capped at 5s");
        }
    }

    pub(super) fn record_complete(&self, peer: NodeId) {
        self.completes.fetch_add(1, Ordering::Relaxed);
        if self.failing.lock().remove(&peer).is_some() {
            tracing::info!(peer = %peer, "presence snapshot sync to peer recovered");
        }
    }

    /// 解不开的帧来自格式不一致或异常的成员，与 source、generation 不符同样回 `NoRoute`，只能靠这个计数区分。
    pub(super) fn record_decode_reject(&self, frame: PeerFrame) {
        self.decode_rejects[frame as usize].fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn record_resync_request(&self) {
        self.resync_requests.fetch_add(1, Ordering::Relaxed);
    }

    /// 被拒的对端会一直重发，只在本进程第一次拒收时告警，后续靠计数观察。
    pub(super) fn record_sequence_ahead_reject(&self, peer: NodeId) {
        if self.sequence_ahead_rejects.fetch_add(1, Ordering::Relaxed) == 0 {
            tracing::warn!(peer = %peer, "presence frame sequence runs too far ahead of the local wall clock; frames from this clock are refused");
        }
    }

    pub(super) fn record_clock_rebase(&self) {
        self.clock_rebases.fetch_add(1, Ordering::Relaxed);
        tracing::warn!(
            "presence sequence ran beyond the admitted lead of the local wall clock; local routes are renumbered and a full snapshot is sent"
        );
    }

    pub(super) fn retain_live(&self, live: &HashMap<NodeId, u64>) {
        self.failing
            .lock()
            .retain(|node, generation| live.get(node) == Some(generation));
    }

    pub(super) fn render(&self, output: &mut String) {
        let _ = writeln!(
            output,
            "# HELP kxed_presence_final_snapshot_abandon_total Final Presence snapshots abandoned per peer after the shutdown deadline without a liveness response."
        );
        let _ = writeln!(
            output,
            "# TYPE kxed_presence_final_snapshot_abandon_total counter"
        );
        let _ = writeln!(
            output,
            "kxed_presence_final_snapshot_abandon_total {}",
            self.final_snapshot_abandons.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            output,
            "# HELP kxed_presence_sync_failure_total Presence snapshot rounds to a peer that failed, by reason."
        );
        let _ = writeln!(output, "# TYPE kxed_presence_sync_failure_total counter");
        for reason in SyncFailure::ALL {
            let _ = writeln!(
                output,
                "kxed_presence_sync_failure_total{{reason=\"{}\"}} {}",
                reason.label(),
                self.failures[reason as usize].load(Ordering::Relaxed)
            );
        }
        let _ = writeln!(
            output,
            "# HELP kxed_presence_sync_complete_total Presence snapshot rounds a peer accepted in full."
        );
        let _ = writeln!(output, "# TYPE kxed_presence_sync_complete_total counter");
        let _ = writeln!(
            output,
            "kxed_presence_sync_complete_total {}",
            self.completes.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            output,
            "# HELP kxed_presence_sync_failing_peers Peers whose latest Presence snapshot round failed."
        );
        let _ = writeln!(output, "# TYPE kxed_presence_sync_failing_peers gauge");
        let _ = writeln!(
            output,
            "kxed_presence_sync_failing_peers {}",
            self.failing.lock().len()
        );
        let _ = writeln!(
            output,
            "# HELP kxed_presence_resync_request_total Full Presence resyncs requested after a missed delivery or an incomplete snapshot."
        );
        let _ = writeln!(output, "# TYPE kxed_presence_resync_request_total counter");
        let _ = writeln!(
            output,
            "kxed_presence_resync_request_total {}",
            self.resync_requests.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            output,
            "# HELP kxed_presence_delivery_miss_total Peers that missed or rejected an incremental Presence broadcast."
        );
        let _ = writeln!(output, "# TYPE kxed_presence_delivery_miss_total counter");
        let _ = writeln!(
            output,
            "kxed_presence_delivery_miss_total {}",
            self.delivery_misses.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            output,
            "# HELP kxed_presence_peer_decode_reject_total Presence peer frames rejected because the payload did not decode, by frame operation."
        );
        let _ = writeln!(
            output,
            "# TYPE kxed_presence_peer_decode_reject_total counter"
        );
        for frame in PeerFrame::ALL {
            let _ = writeln!(
                output,
                "kxed_presence_peer_decode_reject_total{{operation=\"{}\"}} {}",
                frame.label(),
                self.decode_rejects[frame as usize].load(Ordering::Relaxed)
            );
        }
        let _ = writeln!(
            output,
            "# HELP kxed_presence_sequence_ahead_reject_total Presence frames rejected because their sequence led the local wall clock by more than 24 hours."
        );
        let _ = writeln!(
            output,
            "# TYPE kxed_presence_sequence_ahead_reject_total counter"
        );
        let _ = writeln!(
            output,
            "kxed_presence_sequence_ahead_reject_total {}",
            self.sequence_ahead_rejects.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            output,
            "# HELP kxed_presence_clock_rebase_total Times the local Presence clock and routes were renumbered to the current wall clock."
        );
        let _ = writeln!(output, "# TYPE kxed_presence_clock_rebase_total counter");
        let _ = writeln!(
            output,
            "kxed_presence_clock_rebase_total {}",
            self.clock_rebases.load(Ordering::Relaxed)
        );
    }
}
