//! `kxed_placement_*` 指标：放置子系统本身（视图、租约、接管门控），不是
//! 某个具体 Resident 实例的生命周期。

use crate::fence::FenceSkew;
use crate::metrics::write_header;
use kxed_fabric::{DegradedReason, PlacementAgreement};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const CLAIM_OUTCOMES: [&str; 8] = [
    "skipped",
    "released",
    "absent",
    "retained",
    "lease_wait",
    "timeout",
    "stale",
    "backpressure",
];

/// `placement/claim/` 门控的每一次真实结局（docs/RESIDENT.md 第 6 节与第 9 节指标表）；
/// `Skipped` 是步骤 1 的零 RTT 快路径，其余五个都来自真实握手往返或超时。
#[derive(Clone, Copy)]
pub(crate) enum ClaimOutcome {
    Skipped,
    Released,
    Absent,
    Retained,
    LeaseWait,
    Timeout,
    /// 握手期间视图 epoch 变了：前任集合已经过时，放弃并由下一次冷激活重发。
    Stale,
    /// 前任的 peer credit 已满（`AskError::is_backpressure`）。这既不是「它仍持有
    /// key」也不是「它已清干净」的证据，只能退避重试同一个前任。
    Backpressure,
}

fn claim_index(outcome: ClaimOutcome) -> usize {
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

const DEGRADED_REASONS: [&str; 4] = ["empty", "over_limit", "quorum", "quorum_undersized"];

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
    epoch: AtomicU64,
    candidates: AtomicU64,
    degraded: AtomicBool,
    /// 0 = 未 degraded，否则 `degraded_reason_index + 1`。
    degraded_reason: AtomicU64,
    quorum_agreeing_members: AtomicU64,
    quorum_size: AtomicU64,
    lease_expired_total: AtomicU64,
    lease_teardown_total: AtomicU64,
    left_at_evicted_total: AtomicU64,
    fence_skew_total: AtomicU64,
    fence_skew_max_seconds: AtomicU64,
    unstable_identity: AtomicBool,
    /// 自进程启动以来放置租约是否成功刷新过一次；`false` 表示归属判定还没有
    /// 第一份结论，调用方看到的 `Unavailable` 属于启动窗口而不是故障。
    primed: AtomicBool,
    takeover_settled: AtomicBool,
    claim: [AtomicU64; 8],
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

    /// `locate_new`/`locate_existing` 因 `lease_deadline` 过期拒绝时的唯一自增点：进程被
    /// cgroup CPU throttling 或事件循环阻塞冻结的可观测信号。
    pub(crate) fn record_lease_expired(&self) {
        self.lease_expired_total.fetch_add(1, Ordering::Relaxed);
    }

    /// 租约曾失效、视图恢复后把全部已激活实体标记 Relocated 的次数：失效期间
    /// 别的进程可能已经接管，进程内残留的实例状态不能再当作 owner 使用。
    pub(crate) fn record_lease_teardown(&self) {
        self.lease_teardown_total.fetch_add(1, Ordering::Relaxed);
    }

    /// 窗口内的前任离开记录被挤掉的累计次数；非 0 表示接管握手可能漏掉过前
    /// 任，是 fail-open 的唯一可观测证据（见 `view.rs::mark_left`）。
    pub(crate) fn set_left_at_evicted(&self, total: u64) {
        self.left_at_evicted_total.store(total, Ordering::Relaxed);
    }

    /// 本机墙钟落后于某个已知 fence 秒基数的累计次数与最大偏斜。fence 的跨节点
    /// 单调性把「时钟偏斜小于一个 takeover window」当外部前提，这两个值是该前提
    /// 是否仍然成立的唯一运行期证据。
    pub(crate) fn set_fence_skew(&self, skew: FenceSkew) {
        self.fence_skew_total.store(skew.total, Ordering::Relaxed);
        self.fence_skew_max_seconds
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

    /// `placement/claim/` 门控每一次真实结局的唯一自增点；各 outcome 的计数粒度
    /// 见 docs/RESIDENT.md 第 9 节。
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
            self.lease_expired_total.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_placement_lease_teardown_total",
            self.lease_teardown_total.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_placement_left_at_evict_total",
            self.left_at_evicted_total.load(Ordering::Relaxed),
        );
        write_counter(
            &mut output,
            "kxed_placement_fence_skew_total",
            self.fence_skew_total.load(Ordering::Relaxed),
        );
        write_gauge(
            &mut output,
            "kxed_placement_fence_skew_max_seconds",
            self.fence_skew_max_seconds.load(Ordering::Relaxed),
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
            lease_expired_total: self.lease_expired_total.load(Ordering::Relaxed),
            lease_teardown_total: self.lease_teardown_total.load(Ordering::Relaxed),
            left_at_evicted_total: self.left_at_evicted_total.load(Ordering::Relaxed),
            fence_skew_total: self.fence_skew_total.load(Ordering::Relaxed),
            fence_skew_max_seconds: self.fence_skew_max_seconds.load(Ordering::Relaxed),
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

/// 供测试与 host 做值断言的放置指标快照；字段是 `render()` 文本里同一份原
/// 子计数的类型化视图，不是另一份影子状态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlacementMetricsSnapshot {
    pub epoch: u64,
    pub candidates: u64,
    pub degraded: bool,
    pub degraded_reason: Option<DegradedReason>,
    pub quorum_agreeing_members: u64,
    pub quorum_size: u64,
    pub lease_expired_total: u64,
    pub lease_teardown_total: u64,
    pub left_at_evicted_total: u64,
    pub fence_skew_total: u64,
    pub fence_skew_max_seconds: u64,
    pub unstable_identity: bool,
    /// 放置面是否已经完成首次租约刷新。等待归属判定的调用方与测试用它区分
    /// 「还在启动窗口」与「视图健康但本机不是 owner」。
    pub primed: bool,
    /// 接管门控的锚点等待已过：冷激活只剩前任 release 握手，不再因本进程刚就绪或刚恢复租约而返回 `Unavailable`。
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
