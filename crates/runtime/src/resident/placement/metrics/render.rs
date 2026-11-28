//! `kxed_placement_*` Prometheus 文本导出与类型化指标快照。

use super::{claim_index, ClaimOutcome, PlacementMetrics, CLAIM_OUTCOMES, DEGRADED_REASONS};
use crate::fabric::DegradedReason;
use crate::resident::metrics::write_header;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

/// `kxed_placement_*` 指标的类型化快照，与 [`crate::resident::ResidentService::render_metrics`] 读取同一组原子计数器。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlacementMetricsSnapshot {
    pub epoch: u64,
    pub candidates: u64,
    pub degraded: bool,
    pub degraded_reason: Option<DegradedReason>,
    pub quorum_agreeing_members: u64,
    pub quorum_size: u64,
    pub lease_expire_total: u64,
    pub lease_teardown_total: u64,
    pub clock_stall_total: u64,
    pub left_at_evict_total: u64,
    pub fence_skew_total: u64,
    pub fence_skew_max_seconds: u64,
    pub unstable_identity: bool,
    /// 放置子系统是否已完成首次租约刷新，用于区分启动等待窗口与稳态非归属判定。
    pub primed: bool,
    /// 接管门控的启动与恢复静默窗口是否已走完；为 `true` 时冷激活仅需完成前任释放握手。
    pub takeover_settled: bool,
    pub claim_skipped: u64,
    pub claim_released: u64,
    pub claim_absent: u64,
    pub claim_retained: u64,
    pub claim_lease_wait: u64,
    pub claim_timeout: u64,
    pub claim_stale: u64,
    pub claim_backpressure: u64,
}

impl PlacementMetrics {
    pub(crate) fn snapshot(&self) -> PlacementMetricsSnapshot {
        PlacementMetricsSnapshot {
            epoch: self.epoch.load(Ordering::Relaxed),
            candidates: self.candidates.load(Ordering::Relaxed),
            degraded: self.degraded.load(Ordering::Relaxed),
            degraded_reason: match self.degraded_reason.load(Ordering::Relaxed) {
                1 => Some(DegradedReason::Empty),
                2 => Some(DegradedReason::OverLimit),
                3 => Some(DegradedReason::Quorum),
                4 => Some(DegradedReason::QuorumUndersized),
                _ => None,
            },
            quorum_agreeing_members: self.quorum_agreeing_members.load(Ordering::Relaxed),
            quorum_size: self.quorum_size.load(Ordering::Relaxed),
            lease_expire_total: self.lease_expire_total.load(Ordering::Relaxed),
            lease_teardown_total: self.lease_teardown_total.load(Ordering::Relaxed),
            clock_stall_total: self.clock_stall_total.load(Ordering::Relaxed),
            left_at_evict_total: self.left_at_evict_total.load(Ordering::Relaxed),
            fence_skew_total: self.fence_skew_total.load(Ordering::Relaxed),
            fence_skew_max_seconds: self.fence_skew_max_secs.load(Ordering::Relaxed),
            unstable_identity: self.unstable_identity.load(Ordering::Relaxed),
            primed: self.primed.load(Ordering::Relaxed),
            takeover_settled: self.takeover_settled.load(Ordering::Relaxed),
            claim_skipped: self.claim[claim_index(ClaimOutcome::Skipped)].load(Ordering::Relaxed),
            claim_released: self.claim[claim_index(ClaimOutcome::Released)].load(Ordering::Relaxed),
            claim_absent: self.claim[claim_index(ClaimOutcome::Absent)].load(Ordering::Relaxed),
            claim_retained: self.claim[claim_index(ClaimOutcome::Retained)].load(Ordering::Relaxed),
            claim_lease_wait: self.claim[claim_index(ClaimOutcome::LeaseWait)]
                .load(Ordering::Relaxed),
            claim_timeout: self.claim[claim_index(ClaimOutcome::Timeout)].load(Ordering::Relaxed),
            claim_stale: self.claim[claim_index(ClaimOutcome::Stale)].load(Ordering::Relaxed),
            claim_backpressure: self.claim[claim_index(ClaimOutcome::Backpressure)]
                .load(Ordering::Relaxed),
        }
    }

    pub(crate) fn render(&self) -> String {
        let mut output = String::new();
        write_gauge(
            &mut output,
            "kxed_placement_epoch",
            self.epoch.load(Ordering::Relaxed),
        );
        write_gauge(
            &mut output,
            "kxed_placement_candidates",
            self.candidates.load(Ordering::Relaxed),
        );
        write_gauge(
            &mut output,
            "kxed_placement_degraded",
            u64::from(self.degraded.load(Ordering::Relaxed)),
        );
        let reason = self.degraded_reason.load(Ordering::Relaxed);
        write_header(&mut output, "kxed_placement_degraded_reason", "gauge");
        for (index, name) in DEGRADED_REASONS.iter().enumerate() {
            let active = u64::from(reason == index as u64 + 1);
            let _ = writeln!(
                output,
                "kxed_placement_degraded_reason{{reason=\"{name}\"}} {active}"
            );
        }
        write_gauge(
            &mut output,
            "kxed_placement_quorum_agreeing_members",
            self.quorum_agreeing_members.load(Ordering::Relaxed),
        );
        write_gauge(
            &mut output,
            "kxed_placement_quorum_size",
            self.quorum_size.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_placement_lease_expire_total",
            self.lease_expire_total.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_placement_lease_teardown_total",
            self.lease_teardown_total.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_placement_clock_stall_total",
            self.clock_stall_total.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_placement_left_at_evict_total",
            self.left_at_evict_total.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_placement_fence_skew_total",
            self.fence_skew_total.load(Ordering::Relaxed),
        );
        write_gauge(
            &mut output,
            "kxed_placement_fence_skew_max_seconds",
            self.fence_skew_max_secs.load(Ordering::Relaxed),
        );
        write_gauge(
            &mut output,
            "kxed_placement_primed",
            u64::from(self.primed.load(Ordering::Relaxed)),
        );
        write_gauge(
            &mut output,
            "kxed_placement_takeover_settled",
            u64::from(self.takeover_settled.load(Ordering::Relaxed)),
        );
        write_gauge(
            &mut output,
            "kxed_placement_unstable_identity",
            u64::from(self.unstable_identity.load(Ordering::Relaxed)),
        );
        write_single_labeled(
            &mut output,
            "kxed_placement_claim_total",
            "outcome",
            &CLAIM_OUTCOMES,
            &self.claim,
        );
        output
    }
}

fn write_gauge(output: &mut String, name: &str, value: u64) {
    write_header(output, name, "gauge");
    let _ = writeln!(output, "{name} {value}");
}

fn write_counter(output: &mut String, name: &str, value: u64) {
    write_header(output, name, "counter");
    let _ = writeln!(output, "{name} {value}");
}

fn write_single_labeled(
    output: &mut String,
    name: &str,
    label: &str,
    values: &[&str],
    slots: &[AtomicU64],
) {
    write_header(output, name, "counter");
    for (index, value_name) in values.iter().enumerate() {
        let value = slots[index].load(Ordering::Relaxed);
        let _ = writeln!(output, "{name}{{{label}=\"{value_name}\"}} {value}");
    }
}
