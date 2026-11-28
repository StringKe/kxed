//! `kxed_placement_*` 指标：记录放置视图、租约与接管门控的运行期计数。

mod render;

pub use render::PlacementMetricsSnapshot;

use crate::fabric::{DegradedReason, PlacementAgreement};
use crate::resident::fence::FenceSkew;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub(super) const CLAIM_OUTCOMES: [&str; 8] = [
    "skipped",
    "released",
    "absent",
    "retained",
    "lease_wait",
    "timeout",
    "stale",
    "backpressure",
];

/// 接管门控的单次结局分类：`Skipped` 为零 RTT 跳过路径，其余变体对应真实握手往返或超时。
#[derive(Clone, Copy)]
pub(crate) enum ClaimOutcome {
    Skipped,
    Released,
    Absent,
    Retained,
    LeaseWait,
    Timeout,
    /// 握手期间视图或租约代次发生变化，放弃本轮结果并交由后续调用重发。
    Stale,
    /// 前任节点的传输层信用额度耗尽（`AskError::is_backpressure`），退避后向同一前任重试。
    Backpressure,
}

pub(super) fn claim_index(outcome: ClaimOutcome) -> usize {
    match outcome {
        ClaimOutcome::Skipped => 0,
        ClaimOutcome::Released => 1,
        ClaimOutcome::Absent => 2,
        ClaimOutcome::Retained => 3,
        ClaimOutcome::LeaseWait => 4,
        ClaimOutcome::Timeout => 5,
        ClaimOutcome::Stale => 6,
        ClaimOutcome::Backpressure => 7,
    }
}

pub(super) const DEGRADED_REASONS: [&str; 4] =
    ["empty", "over_limit", "quorum", "quorum_undersized"];

fn degraded_reason_index(reason: DegradedReason) -> usize {
    match reason {
        DegradedReason::Empty => 0,
        DegradedReason::OverLimit => 1,
        DegradedReason::Quorum => 2,
        DegradedReason::QuorumUndersized => 3,
    }
}

#[derive(Default)]
pub(crate) struct PlacementMetrics {
    pub(super) epoch: AtomicU64,
    pub(super) candidates: AtomicU64,
    pub(super) degraded: AtomicBool,
    /// `0` 表示健康，非零值为 `degraded_reason_index + 1`。
    pub(super) degraded_reason: AtomicU64,
    pub(super) quorum_agreeing_members: AtomicU64,
    pub(super) quorum_size: AtomicU64,
    pub(super) lease_expire_total: AtomicU64,
    pub(super) lease_teardown_total: AtomicU64,
    pub(super) clock_stall_total: AtomicU64,
    pub(super) left_at_evict_total: AtomicU64,
    pub(super) fence_skew_total: AtomicU64,
    pub(super) fence_skew_max_secs: AtomicU64,
    pub(super) unstable_identity: AtomicBool,
    pub(super) primed: AtomicBool,
    pub(super) takeover_settled: AtomicBool,
    pub(super) claim: [AtomicU64; 8],
}

impl PlacementMetrics {
    pub(crate) fn set_epoch(&self, epoch: u64) {
        self.epoch.store(epoch, Ordering::Relaxed);
    }

    pub(crate) fn set_candidates(&self, candidates: usize) {
        self.candidates.store(candidates as u64, Ordering::Relaxed);
    }

    pub(crate) fn set_degraded(&self, degraded: bool) {
        self.degraded.store(degraded, Ordering::Relaxed);
    }

    pub(crate) fn set_degraded_reason(&self, reason: Option<DegradedReason>) {
        let encoded = reason.map_or(0, |reason| degraded_reason_index(reason) as u64 + 1);
        self.degraded_reason.store(encoded, Ordering::Relaxed);
    }

    pub(crate) fn set_agreement(&self, agreement: PlacementAgreement) {
        self.quorum_agreeing_members
            .store(agreement.agreeing as u64, Ordering::Relaxed);
        self.quorum_size
            .store(agreement.quorum as u64, Ordering::Relaxed);
    }

    /// `locate_new` 或 `locate_existing` 因租约过期拒绝准入时递增，反映调度阻塞或 CPU 节流导致的续约滞后。
    pub(crate) fn record_lease_expire(&self) {
        self.lease_expire_total.fetch_add(1, Ordering::Relaxed);
    }

    /// 租约过期后触发全量本地实体停用回收的累计次数。
    pub(crate) fn record_lease_teardown(&self) {
        self.lease_teardown_total.fetch_add(1, Ordering::Relaxed);
    }

    /// 对端时钟领先触发本机租约撤销的累计次数，反映整机挂起导致的单调钟停滞。
    pub(crate) fn record_clock_stall(&self) {
        self.clock_stall_total.fetch_add(1, Ordering::Relaxed);
    }

    /// 接管窗口内的离开记录因环形缓冲满而发生淘汰的累计次数。
    pub(crate) fn set_left_at_evict(&self, total: u64) {
        self.left_at_evict_total.store(total, Ordering::Relaxed);
    }

    /// 同步本机墙钟相对已知 fence 秒基数的落后次数与最大秒级偏斜。
    pub(crate) fn set_fence_skew(&self, skew: FenceSkew) {
        self.fence_skew_total.store(skew.total, Ordering::Relaxed);
        self.fence_skew_max_secs
            .store(skew.max_secs, Ordering::Relaxed);
    }

    pub(crate) fn set_primed(&self, primed: bool) {
        self.primed.store(primed, Ordering::Relaxed);
    }

    pub(crate) fn set_takeover_settled(&self, settled: bool) {
        self.takeover_settled.store(settled, Ordering::Relaxed);
    }

    pub(crate) fn set_unstable_identity(&self, unstable: bool) {
        self.unstable_identity.store(unstable, Ordering::Relaxed);
    }

    pub(crate) fn record_claim(&self, outcome: ClaimOutcome) {
        self.claim[claim_index(outcome)].fetch_add(1, Ordering::Relaxed);
    }
}
