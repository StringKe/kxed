//! Livecell 转发面指标：全部为进程内原子计数，渲染进 /metrics 的 Prometheus 文本。

mod runtime;

pub use runtime::runtime_metrics;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ForwardOp {
    Render,
    Message,
    Connect,
    Detach,
    UploadAuth,
    UploadCommit,
    Notify,
    NotificationAction,
    Relay,
    Fetch,
}

impl ForwardOp {
    pub(crate) const ALL: [ForwardOp; 10] = [
        ForwardOp::Render,
        ForwardOp::Message,
        ForwardOp::Connect,
        ForwardOp::Detach,
        ForwardOp::UploadAuth,
        ForwardOp::UploadCommit,
        ForwardOp::Notify,
        ForwardOp::NotificationAction,
        ForwardOp::Relay,
        ForwardOp::Fetch,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ForwardOp::Render => "render",
            ForwardOp::Message => "message",
            ForwardOp::Connect => "connect",
            ForwardOp::Detach => "detach",
            ForwardOp::UploadAuth => "upload_auth",
            ForwardOp::UploadCommit => "upload_commit",
            ForwardOp::Notify => "notify",
            ForwardOp::NotificationAction => "notification_action",
            ForwardOp::Relay => "relay",
            ForwardOp::Fetch => "fetch",
        }
    }

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|op| *op == self)
            .expect("known op")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ForwardOutcome {
    Ok,
    Missing,
    Draining,
    Busy,
    Timeout,
    PeerDead,
    Closed,
    NoRoute,
    TooLarge,
    HeaderTooLarge,
    Overloaded,
    Interrupted,
}

impl ForwardOutcome {
    pub(crate) const ALL: [ForwardOutcome; 12] = [
        ForwardOutcome::Ok,
        ForwardOutcome::Missing,
        ForwardOutcome::Draining,
        ForwardOutcome::Busy,
        ForwardOutcome::Timeout,
        ForwardOutcome::PeerDead,
        ForwardOutcome::Closed,
        ForwardOutcome::NoRoute,
        ForwardOutcome::TooLarge,
        ForwardOutcome::HeaderTooLarge,
        ForwardOutcome::Overloaded,
        ForwardOutcome::Interrupted,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ForwardOutcome::Ok => "ok",
            ForwardOutcome::Missing => "missing",
            ForwardOutcome::Draining => "draining",
            ForwardOutcome::Busy => "busy",
            ForwardOutcome::Timeout => "timeout",
            ForwardOutcome::PeerDead => "peer_dead",
            ForwardOutcome::Closed => "closed",
            ForwardOutcome::NoRoute => "no_route",
            ForwardOutcome::TooLarge => "too_large",
            ForwardOutcome::HeaderTooLarge => "header_too_large",
            ForwardOutcome::Overloaded => "overloaded",
            ForwardOutcome::Interrupted => "interrupted",
        }
    }

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|outcome| *outcome == self)
            .expect("known outcome")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RemountOutcome {
    Ok,
    Invalid,
    Capacity,
    SessionForked,
}

impl RemountOutcome {
    fn as_str(self) -> &'static str {
        match self {
            RemountOutcome::Ok => "ok",
            RemountOutcome::Invalid => "invalid",
            RemountOutcome::Capacity => "capacity",
            RemountOutcome::SessionForked => "session_forked",
        }
    }

    fn index(self) -> usize {
        match self {
            RemountOutcome::Ok => 0,
            RemountOutcome::Invalid => 1,
            RemountOutcome::Capacity => 2,
            RemountOutcome::SessionForked => 3,
        }
    }
}

const LOCATE_RESULTS: [&str; 4] = ["local", "foreign", "gone", "unsettled"];

const RELAY_TARGETS: [&str; 2] = ["topic", "all"];
const RELAY_OUTCOMES: [&str; 3] = ["sent", "rejected", "delivered"];

pub(crate) struct LivecellMetrics {
    locate: [AtomicU64; 4],
    forward: Vec<[AtomicU64; 12]>,
    forward_micros: [AtomicU64; 10],
    remount: [AtomicU64; 4],
    relay: [[AtomicU64; RELAY_OUTCOMES.len()]; RELAY_TARGETS.len()],
    inflight_rejected: AtomicU64,
    rate_rejected: AtomicU64,
    asset_dropped: AtomicU64,
}

impl LivecellMetrics {
    pub(crate) fn new() -> Self {
        Self {
            locate: Default::default(),
            forward: (0..ForwardOp::ALL.len())
                .map(|_| Default::default())
                .collect(),
            forward_micros: Default::default(),
            remount: Default::default(),
            relay: Default::default(),
            inflight_rejected: AtomicU64::new(0),
            rate_rejected: AtomicU64::new(0),
            asset_dropped: AtomicU64::new(0),
        }
    }

    pub(crate) fn record_locate(&self, result: &str) {
        if let Some(index) = LOCATE_RESULTS.iter().position(|label| *label == result) {
            self.locate[index].fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn record_forward(&self, op: ForwardOp, outcome: ForwardOutcome) {
        self.forward[op.index()][outcome.index()].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_forward_micros(&self, op: ForwardOp, micros: u64) {
        self.forward_micros[op.index()].fetch_add(micros, Ordering::Relaxed);
    }

    pub(crate) fn record_remount(&self, outcome: RemountOutcome) {
        self.remount[outcome.index()].fetch_add(1, Ordering::Relaxed);
    }

    /// ClusterRelay 扇出观测：sent/rejected 是发送侧每个 peer 的 tell 结果，
    /// delivered 是接收侧每次本地投递。
    pub(crate) fn record_relay(&self, target: &str, outcome: &str) {
        let Some(target_index) = RELAY_TARGETS.iter().position(|label| *label == target) else {
            return;
        };
        let Some(outcome_index) = RELAY_OUTCOMES.iter().position(|label| *label == outcome) else {
            return;
        };
        self.relay[target_index][outcome_index].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_inflight_rejected(&self) {
        self.inflight_rejected.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_rate_rejected(&self) {
        self.rate_rejected.fetch_add(1, Ordering::Relaxed);
    }

    /// foreign relay 的资产在本机注册表缺失时只能丢弃，morph 仍会投递到一份缺样式的 DOM。
    /// 这条计数是判断「页面样式错乱」是否源于 relay 丢资产的唯一定量信号。
    pub(crate) fn record_asset_dropped(&self) {
        self.asset_dropped.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "# TYPE kxed_livecell_locate_total counter");
        for (index, label) in LOCATE_RESULTS.iter().enumerate() {
            let _ = writeln!(
                out,
                "kxed_livecell_locate_total{{result=\"{label}\"}} {}",
                self.locate[index].load(Ordering::Relaxed)
            );
        }
        let _ = writeln!(out, "# TYPE kxed_livecell_forward_total counter");
        for (op_index, op) in ForwardOp::ALL.iter().enumerate() {
            for outcome in ForwardOutcome::ALL {
                let value = self.forward[op_index][outcome.index()].load(Ordering::Relaxed);
                let _ = writeln!(
                    out,
                    "kxed_livecell_forward_total{{op=\"{}\",outcome=\"{}\"}} {value}",
                    op.as_str(),
                    outcome.as_str()
                );
            }
        }
        let _ = writeln!(out, "# TYPE kxed_livecell_forward_micros_total counter");
        for (op_index, op) in ForwardOp::ALL.iter().enumerate() {
            let _ = writeln!(
                out,
                "kxed_livecell_forward_micros_total{{op=\"{}\"}} {}",
                op.as_str(),
                self.forward_micros[op_index].load(Ordering::Relaxed)
            );
        }
        let _ = writeln!(out, "# TYPE kxed_livecell_remount_total counter");
        for outcome in [
            RemountOutcome::Ok,
            RemountOutcome::Invalid,
            RemountOutcome::Capacity,
            RemountOutcome::SessionForked,
        ] {
            let _ = writeln!(
                out,
                "kxed_livecell_remount_total{{outcome=\"{}\"}} {}",
                outcome.as_str(),
                self.remount[outcome.index()].load(Ordering::Relaxed)
            );
        }
        let _ = writeln!(out, "# TYPE kxed_livecell_relay_total counter");
        for (target_index, target) in RELAY_TARGETS.iter().enumerate() {
            for (outcome_index, outcome) in RELAY_OUTCOMES.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "kxed_livecell_relay_total{{target=\"{target}\",outcome=\"{outcome}\"}} {}",
                    self.relay[target_index][outcome_index].load(Ordering::Relaxed)
                );
            }
        }
        let _ = writeln!(
            out,
            "# TYPE kxed_livecell_forward_inflight_rejected_total counter"
        );
        let _ = writeln!(
            out,
            "kxed_livecell_forward_inflight_rejected_total {}",
            self.inflight_rejected.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            out,
            "# TYPE kxed_livecell_forward_rate_rejected_total counter"
        );
        let _ = writeln!(
            out,
            "kxed_livecell_forward_rate_rejected_total {}",
            self.rate_rejected.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            out,
            "# TYPE kxed_livecell_relay_asset_dropped_total counter"
        );
        let _ = writeln!(
            out,
            "kxed_livecell_relay_asset_dropped_total {}",
            self.asset_dropped.load(Ordering::Relaxed)
        );
        out
    }
}

/// forward 未启动时的零值渲染：/metrics 的时间序列不能因为 N=1 就整组消失，
/// 否则告警规则会把「没有这条曲线」和「值为 0」混为一谈。
pub fn idle_metrics() -> String {
    Arc::new(LivecellMetrics::new()).render()
}
