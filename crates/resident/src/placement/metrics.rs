//! `kxed_placement_*` 指标：放置子系统本身（视图、租约、接管门控），不是
//! 某个具体 Resident 实例的生命周期。

use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const CLAIM_OUTCOMES: [&str; 6] = [
    "skipped",
    "released",
    "absent",
    "retained",
    "lease_wait",
    "timeout",
];

/// `placement/claim.rs` 门控的每一次真实结局（设计 §5.2、任务 metrics 表）；
/// `Skipped` 是步骤 1 的零 RTT 快路径，其余五个都来自真实握手往返或超时。
#[derive(Clone, Copy)]
pub(crate) enum ClaimOutcome {
    Skipped,
    Released,
    Absent,
    Retained,
    LeaseWait,
    Timeout,
}

fn claim_index(outcome: ClaimOutcome) -> usize {
    match outcome {
        ClaimOutcome::Skipped => 0,
        ClaimOutcome::Released => 1,
        ClaimOutcome::Absent => 2,
        ClaimOutcome::Retained => 3,
        ClaimOutcome::LeaseWait => 4,
        ClaimOutcome::Timeout => 5,
    }
}

#[derive(Default)]
pub(crate) struct PlacementMetrics {
    epoch: AtomicU64,
    candidates: AtomicU64,
    degraded: AtomicBool,
    lease_expired_total: AtomicU64,
    unstable_identity: AtomicBool,
    claim: [AtomicU64; 6],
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

    /// `admit()` 因 `lease_deadline` 过期返回 false 时的唯一自增点：进程被
    /// cgroup CPU throttling 或事件循环阻塞冻结的可观测信号。
    pub(crate) fn record_lease_expired(&self) {
        self.lease_expired_total.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn set_unstable_identity(&self, unstable: bool) {
        self.unstable_identity.store(unstable, Ordering::Relaxed);
    }

    /// `placement/claim.rs` 门控每一次真实结局的唯一自增点；稳态下
    /// `retained` 与 `lease_wait` 应恒为 0，这是设计 §5.4(2) 给出的「无双
    /// owner」可观测判据。
    pub(crate) fn record_claim(&self, outcome: ClaimOutcome) {
        self.claim[claim_index(outcome)].fetch_add(1, Ordering::Relaxed);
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
        write_counter(
            &mut output,
            "kxed_placement_lease_expired_total",
            self.lease_expired_total.load(Ordering::Relaxed),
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

    pub(crate) fn snapshot(&self) -> PlacementMetricsSnapshot {
        PlacementMetricsSnapshot {
            epoch: self.epoch.load(Ordering::Relaxed),
            candidates: self.candidates.load(Ordering::Relaxed),
            degraded: self.degraded.load(Ordering::Relaxed),
            lease_expired_total: self.lease_expired_total.load(Ordering::Relaxed),
            unstable_identity: self.unstable_identity.load(Ordering::Relaxed),
            claim_skipped: self.claim[claim_index(ClaimOutcome::Skipped)].load(Ordering::Relaxed),
            claim_released: self.claim[claim_index(ClaimOutcome::Released)].load(Ordering::Relaxed),
            claim_absent: self.claim[claim_index(ClaimOutcome::Absent)].load(Ordering::Relaxed),
            claim_retained: self.claim[claim_index(ClaimOutcome::Retained)].load(Ordering::Relaxed),
            claim_lease_wait: self.claim[claim_index(ClaimOutcome::LeaseWait)]
                .load(Ordering::Relaxed),
            claim_timeout: self.claim[claim_index(ClaimOutcome::Timeout)].load(Ordering::Relaxed),
        }
    }
}

fn write_gauge(output: &mut String, name: &str, value: u64) {
    let _ = writeln!(output, "# TYPE {name} gauge");
    let _ = writeln!(output, "{name} {value}");
}

fn write_counter(output: &mut String, name: &str, value: u64) {
    let _ = writeln!(output, "# TYPE {name} counter");
    let _ = writeln!(output, "{name} {value}");
}

fn write_single_labeled(
    output: &mut String,
    name: &str,
    label: &str,
    values: &[&str],
    slots: &[AtomicU64],
) {
    let _ = writeln!(output, "# TYPE {name} counter");
    for (index, value_name) in values.iter().enumerate() {
        let value = slots[index].load(Ordering::Relaxed);
        let _ = writeln!(output, "{name}{{{label}=\"{value_name}\"}} {value}");
    }
}

/// 供测试与 host 做值断言的放置指标快照；字段是 `render()` 文本里同一份原
/// 子计数的类型化视图，不是另一份影子状态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlacementMetricsSnapshot {
    pub epoch: u64,
    pub candidates: u64,
    pub degraded: bool,
    pub lease_expired_total: u64,
    pub unstable_identity: bool,
    pub claim_skipped: u64,
    pub claim_released: u64,
    pub claim_absent: u64,
    pub claim_retained: u64,
    pub claim_lease_wait: u64,
    pub claim_timeout: u64,
}
