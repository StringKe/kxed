//! Livecell 转发面指标：全部为进程内原子计数，渲染进 /metrics 的 Prometheus 文本。

mod labels;
mod runtime;

pub(crate) use labels::{ForwardOp, ForwardOutcome, PushDrop, RemountOutcome};
pub use runtime::runtime_metrics;

use labels::{LOCATE_RESULTS, RELAY_OUTCOMES, RELAY_TARGETS};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

type OutcomeRow = [AtomicU64; ForwardOutcome::ALL.len()];

pub(crate) struct LivecellMetrics {
    locate: [AtomicU64; 4],
    forward: Vec<OutcomeRow>,
    forward_micros: [AtomicU64; ForwardOp::ALL.len()],
    owner: Vec<OutcomeRow>,
    owner_micros: [AtomicU64; ForwardOp::ALL.len()],
    remount: [AtomicU64; RemountOutcome::ALL.len()],
    relay: [[AtomicU64; RELAY_OUTCOMES.len()]; RELAY_TARGETS.len()],
    push_drop: [AtomicU64; PushDrop::ALL.len()],
    forward_in_flight_reject: AtomicU64,
    forward_rate_reject: AtomicU64,
    relay_asset_drop: AtomicU64,
}

impl LivecellMetrics {
    pub(crate) fn new() -> Self {
        let rows = || {
            (0..ForwardOp::ALL.len())
                .map(|_| Default::default())
                .collect()
        };
        Self {
            locate: Default::default(),
            forward: rows(),
            forward_micros: Default::default(),
            owner: rows(),
            owner_micros: Default::default(),
            remount: Default::default(),
            relay: Default::default(),
            push_drop: Default::default(),
            forward_in_flight_reject: AtomicU64::new(0),
            forward_rate_reject: AtomicU64::new(0),
            relay_asset_drop: AtomicU64::new(0),
        }
    }

    pub(crate) fn record_locate(&self, result: &str) {
        if let Some(index) = LOCATE_RESULTS.iter().position(|label| *label == result) {
            self.locate[index].fetch_add(1, Ordering::Relaxed);
        }
    }

    /// 接入节点视角：一次转发在这里恰好记一次，失败率告警只看这一侧。
    pub(crate) fn record_forward(&self, op: ForwardOp, outcome: ForwardOutcome) {
        self.forward[op.index()][outcome.index()].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_forward_micros(&self, op: ForwardOp, micros: u64) {
        self.forward_micros[op.index()].fetch_add(micros, Ordering::Relaxed);
    }

    /// owner 视角的同一次转发单列一个 family：与接入侧同名相加会稀释失败率。
    pub(crate) fn record_owner(&self, op: ForwardOp, outcome: ForwardOutcome, micros: u64) {
        self.owner[op.index()][outcome.index()].fetch_add(1, Ordering::Relaxed);
        self.owner_micros[op.index()].fetch_add(micros, Ordering::Relaxed);
    }

    pub(crate) fn record_remount(&self, outcome: RemountOutcome) {
        self.remount[outcome.index()].fetch_add(1, Ordering::Relaxed);
    }

    /// ClusterRelay 扇出观测：sent/rejected 是发送侧每个 peer 的 tell 结果，
    /// delivered 是接收侧每次本地投递，skipped 是接收侧按规则放弃的帧。
    pub(crate) fn record_relay(&self, target: &str, outcome: &str) {
        let Some(target_index) = RELAY_TARGETS.iter().position(|label| *label == target) else {
            return;
        };
        let Some(outcome_index) = RELAY_OUTCOMES.iter().position(|label| *label == outcome) else {
            return;
        };
        self.relay[target_index][outcome_index].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_push_drop(&self, reason: PushDrop) {
        self.push_drop[reason.index()].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_forward_in_flight_reject(&self) {
        self.forward_in_flight_reject
            .fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_forward_rate_reject(&self) {
        self.forward_rate_reject.fetch_add(1, Ordering::Relaxed);
    }

    /// foreign relay 的资产在本机注册表缺失时只能丢弃，morph 仍会投递到一份缺样式的 DOM。
    /// 这条计数是判断「页面样式错乱」是否源于 relay 丢资产的唯一定量信号。
    pub(crate) fn record_relay_asset_drop(&self) {
        self.relay_asset_drop.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn render(&self) -> String {
        let mut out = String::new();
        header(
            &mut out,
            "kxed_livecell_locate_total",
            "Livecell page and session token locations resolved by this node.",
            "counter",
        );
        for (index, label) in LOCATE_RESULTS.iter().enumerate() {
            let _ = writeln!(
                out,
                "kxed_livecell_locate_total{{outcome=\"{label}\"}} {}",
                self.locate[index].load(Ordering::Relaxed)
            );
        }
        render_outcomes(
            &mut out,
            "kxed_livecell_forward_total",
            "Livecell operations forwarded to the owning node, counted on the entry node.",
            &self.forward,
        );
        render_seconds(
            &mut out,
            "kxed_livecell_forward_seconds_total",
            "Time spent forwarding Livecell operations, measured on the entry node.",
            &self.forward_micros,
        );
        render_outcomes(
            &mut out,
            "kxed_livecell_forward_owner_total",
            "Forwarded Livecell operations handled by this node as owner.",
            &self.owner,
        );
        render_seconds(
            &mut out,
            "kxed_livecell_forward_owner_seconds_total",
            "Time spent handling forwarded Livecell operations as owner.",
            &self.owner_micros,
        );
        header(
            &mut out,
            "kxed_livecell_remount_total",
            "Livecell page remounts by outcome.",
            "counter",
        );
        for outcome in RemountOutcome::ALL {
            let _ = writeln!(
                out,
                "kxed_livecell_remount_total{{outcome=\"{}\"}} {}",
                outcome.as_str(),
                self.remount[outcome.index()].load(Ordering::Relaxed)
            );
        }
        header(
            &mut out,
            "kxed_livecell_relay_total",
            "Livecell cluster relay frames by target and outcome.",
            "counter",
        );
        for (target_index, target) in RELAY_TARGETS.iter().enumerate() {
            for (outcome_index, outcome) in RELAY_OUTCOMES.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "kxed_livecell_relay_total{{target=\"{target}\",outcome=\"{outcome}\"}} {}",
                    self.relay[target_index][outcome_index].load(Ordering::Relaxed)
                );
            }
        }
        header(
            &mut out,
            "kxed_livecell_push_drop_total",
            "Livecell server pushes dropped as a whole, by reason.",
            "counter",
        );
        for reason in PushDrop::ALL {
            let _ = writeln!(
                out,
                "kxed_livecell_push_drop_total{{reason=\"{}\"}} {}",
                reason.as_str(),
                self.push_drop[reason.index()].load(Ordering::Relaxed)
            );
        }
        render_counter(
            &mut out,
            "kxed_livecell_forward_in_flight_reject_total",
            "Livecell forwards rejected because the in-flight limit was reached.",
            &self.forward_in_flight_reject,
        );
        render_counter(
            &mut out,
            "kxed_livecell_forward_rate_reject_total",
            "Livecell forwards rejected by the per-source rate limit.",
            &self.forward_rate_reject,
        );
        render_counter(
            &mut out,
            "kxed_livecell_relay_asset_drop_total",
            "Relayed Livecell assets dropped because the local registry lacks them.",
            &self.relay_asset_drop,
        );
        out
    }
}

pub(crate) fn header(out: &mut String, family: &str, help: &str, kind: &str) {
    let _ = writeln!(out, "# HELP {family} {help}");
    let _ = writeln!(out, "# TYPE {family} {kind}");
}

fn render_outcomes(out: &mut String, family: &str, help: &str, rows: &[OutcomeRow]) {
    header(out, family, help, "counter");
    for (op_index, op) in ForwardOp::ALL.iter().enumerate() {
        for outcome in ForwardOutcome::ALL {
            let _ = writeln!(
                out,
                "{family}{{operation=\"{}\",outcome=\"{}\"}} {}",
                op.as_str(),
                outcome.as_str(),
                rows[op_index][outcome.index()].load(Ordering::Relaxed)
            );
        }
    }
}

/// 内部按微秒累计，导出按秒，与其他 family 的时间单位一致。
fn render_seconds(out: &mut String, family: &str, help: &str, micros: &[AtomicU64]) {
    header(out, family, help, "counter");
    for (op_index, op) in ForwardOp::ALL.iter().enumerate() {
        let _ = writeln!(
            out,
            "{family}{{operation=\"{}\"}} {}",
            op.as_str(),
            seconds(micros[op_index].load(Ordering::Relaxed))
        );
    }
}

pub(crate) fn seconds(micros: u64) -> String {
    format!("{:.6}", micros as f64 / 1e6)
}

fn render_counter(out: &mut String, family: &str, help: &str, value: &AtomicU64) {
    header(out, family, help, "counter");
    let _ = writeln!(out, "{family} {}", value.load(Ordering::Relaxed));
}

/// forward 未启动时的零值渲染：/metrics 的时间序列不能因为 N=1 就整组消失，
/// 否则告警规则会把「没有这条曲线」和「值为 0」混为一谈。
pub fn idle_metrics() -> String {
    Arc::new(LivecellMetrics::new()).render()
}

#[cfg(test)]
mod tests {
    use super::{ForwardOp, LivecellMetrics};

    #[test]
    fn forward_durations_render_in_seconds_with_help() {
        let metrics = LivecellMetrics::new();
        metrics.record_forward_micros(ForwardOp::Render, 1500);
        let rendered = metrics.render();
        assert!(
            rendered
                .contains("kxed_livecell_forward_seconds_total{operation=\"render\"} 0.001500\n"),
            "{rendered}"
        );
        assert!(
            rendered.contains(
                "kxed_livecell_forward_owner_seconds_total{operation=\"render\"} 0.000000\n"
            ),
            "{rendered}"
        );
        assert!(!rendered.contains("micros"), "{rendered}");
        for line in rendered.lines().filter(|line| line.starts_with("# TYPE ")) {
            let family = line.split(' ').nth(2).unwrap();
            assert!(
                rendered.contains(&format!("# HELP {family} ")),
                "{family} has no HELP"
            );
        }
    }
}
