//! Prometheus 文本渲染：固定低基数序列，只有 credit 带 peer 标签。

use super::{CloseReason, Metrics, ASK_REASONS, DESTS, DROP_REASONS, REASONS};
use crate::types::NodeId;
use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering};

impl Metrics {
    pub(crate) fn render(&self, credits: &[(NodeId, u32)]) -> String {
        let mut out = String::with_capacity(2048);
        out.push_str("# TYPE kxed_fabric_tell_ok_total counter\n");
        for (idx, label) in DESTS.iter().enumerate() {
            let _ = writeln!(
                out,
                "kxed_fabric_tell_ok_total{{dest=\"{label}\"}} {}",
                self.tell_ok_by_dest[idx].load(Ordering::Relaxed)
            );
        }
        out.push_str("# TYPE kxed_fabric_tell_busy_total counter\n");
        for (idx, label) in DESTS.iter().enumerate() {
            let _ = writeln!(
                out,
                "kxed_fabric_tell_busy_total{{dest=\"{label}\"}} {}",
                self.tell_busy_by_dest[idx].load(Ordering::Relaxed)
            );
        }
        out.push_str("# TYPE kxed_fabric_tell_reject_total counter\n");
        for (idx, label) in REASONS.iter().enumerate() {
            let _ = writeln!(
                out,
                "kxed_fabric_tell_reject_total{{reason=\"{label}\"}} {}",
                self.tell_reject_by_reason[idx].load(Ordering::Relaxed)
            );
        }
        out.push_str("# TYPE kxed_fabric_session_closed_total counter\n");
        for reason in CloseReason::ALL {
            let _ = writeln!(
                out,
                "kxed_fabric_session_closed_total{{reason=\"{}\"}} {}",
                reason.label(),
                self.session_closed_by_reason[reason as usize].load(Ordering::Relaxed)
            );
        }
        render_scalar(
            &mut out,
            "kxed_fabric_ask_ok_total",
            "counter",
            &self.ask_ok,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_ask_timeout_total",
            "counter",
            &self.ask_timeout,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_ask_inflight",
            "gauge",
            &self.ask_inflight,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_remote_ask_inflight",
            "gauge",
            &self.remote_ask_inflight,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_ask_cancel_sent_total",
            "counter",
            &self.ask_cancel_sent,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_ask_cancel_received_total",
            "counter",
            &self.ask_cancel_received,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_ask_cancel_unknown_total",
            "counter",
            &self.ask_cancel_unknown,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_ask_cancel_queue_reject_total",
            "counter",
            &self.ask_cancel_queue_reject,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_ask_cancel_tombstone_evicted_total",
            "counter",
            &self.ask_cancel_tombstone_evicted,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_ack_inflight",
            "gauge",
            &self.ack_inflight,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_ask_table_full_total",
            "counter",
            &self.ask_table_full,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_ack_table_full_total",
            "counter",
            &self.ack_table_full,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_ask_peer_quota_full_total",
            "counter",
            &self.ask_peer_quota_full,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_ack_peer_quota_full_total",
            "counter",
            &self.ack_peer_quota_full,
        );
        render_labeled(
            &mut out,
            "kxed_fabric_inbound_drop_total",
            &DROP_REASONS,
            &self.inbound_drop_by_reason,
        );
        render_labeled(
            &mut out,
            "kxed_fabric_ask_reject_total",
            &ASK_REASONS,
            &self.ask_reject_by_reason,
        );
        render_scalar(&mut out, "kxed_fabric_sessions", "gauge", &self.sessions);
        render_scalar(
            &mut out,
            "kxed_fabric_live_nodes",
            "gauge",
            &self.live_nodes,
        );
        render_scalar(&mut out, "kxed_connections", "gauge", &self.connections);
        render_scalar(
            &mut out,
            "kxed_topic_partial_busy_total",
            "counter",
            &self.topic_partial_busy,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_handshake_reject_total",
            "counter",
            &self.handshake_reject,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_auth_reject_total",
            "counter",
            &self.auth_reject,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_gossip_auth_reject_total",
            "counter",
            &self.gossip_auth_reject,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_foreign_settle_total",
            "counter",
            &self.foreign_settle,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_placement_quorum_undersized",
            "gauge",
            &self.placement_quorum_undersized,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_placement_silent_peers",
            "gauge",
            &self.placement_silent_peers,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_placement_excluded_peers",
            "gauge",
            &self.placement_excluded_peers,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_peak_live_nodes",
            "gauge",
            &self.peak_live_nodes,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_over_capacity",
            "gauge",
            &self.over_capacity,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_dial_failed_total",
            "counter",
            &self.dial_failed,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_seed_resolve_failed_total",
            "counter",
            &self.seed_resolve_failed,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_accept_handshake_failed_total",
            "counter",
            &self.accept_handshake_failed,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_accept_peer_reject_total",
            "counter",
            &self.accept_peer_reject,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_hello_version_mismatch_total",
            "counter",
            &self.hello_version_mismatch,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_accept_error_total",
            "counter",
            &self.accept_error,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_silent_session_reaped_total",
            "counter",
            &self.silent_session_reaped,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_user_convergence_fanout_total",
            "counter",
            &self.user_convergence_fanout,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_user_convergence_suppressed_total",
            "counter",
            &self.user_convergence_suppressed,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_user_convergence_acked_full_total",
            "counter",
            &self.user_convergence_acked_full,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_task_reject_total",
            "counter",
            &self.task_reject,
        );
        render_scalar(
            &mut out,
            "kxed_fabric_task_failure_total",
            "counter",
            &self.task_failure,
        );
        out.push_str("# TYPE kxed_fabric_credit gauge\n");
        for (peer, credit) in credits {
            let _ = writeln!(
                out,
                "kxed_fabric_credit{{peer=\"{}\"}} {credit}",
                peer.hex()
            );
        }
        out
    }
}

fn render_labeled(out: &mut String, name: &str, labels: &[&str], values: &[AtomicU64]) {
    let _ = writeln!(out, "# TYPE {name} counter");
    for (label, value) in labels.iter().zip(values) {
        let _ = writeln!(
            out,
            "{name}{{reason=\"{label}\"}} {}",
            value.load(Ordering::Relaxed)
        );
    }
}

fn render_scalar(out: &mut String, name: &str, kind: &str, value: &AtomicU64) {
    let _ = writeln!(out, "# TYPE {name} {kind}");
    let _ = writeln!(out, "{name} {}", value.load(Ordering::Relaxed));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Dest;

    #[test]
    fn prometheus_has_required_fabric_series() {
        let metrics = Metrics::default();
        metrics.record_tell_ok(&Dest::Local);
        metrics.record_tell_busy(&Dest::Node(NodeId(2)));
        let text = metrics.render(&[(NodeId(2), 31)]);
        assert!(text.contains("kxed_fabric_tell_ok_total{dest=\"local\"} 1"));
        assert!(text.contains("kxed_fabric_tell_busy_total{dest=\"node\"} 1"));
        assert!(text.contains("kxed_fabric_tell_reject_total{reason=\"busy\"} 1"));
        assert!(text.contains("kxed_fabric_tell_reject_total{reason=\"encode\"} 0"));
        assert!(text.contains("kxed_fabric_inbound_drop_total{reason=\"session_closed\"} 0"));
        assert!(text.contains("kxed_fabric_ask_reject_total{reason=\"busy\"} 0"));
        assert!(text.contains("kxed_fabric_ask_peer_quota_full_total 0"));
        assert!(text.contains("kxed_fabric_ack_peer_quota_full_total 0"));
        assert!(text.contains("kxed_fabric_user_convergence_suppressed_total 0"));
        assert!(text.contains("kxed_fabric_user_convergence_acked_full_total 0"));
        assert!(text.contains("kxed_fabric_remote_ask_inflight 0"));
        assert!(text.contains("kxed_fabric_ask_cancel_sent_total 0"));
        assert!(text.contains("kxed_fabric_ask_cancel_received_total 0"));
        assert!(text.contains("kxed_fabric_ask_cancel_unknown_total 0"));
        assert!(text.contains("kxed_fabric_ask_cancel_queue_reject_total 0"));
        assert!(text.contains("kxed_fabric_ask_cancel_tombstone_evicted_total 0"));
        assert!(text.contains("kxed_fabric_gossip_auth_reject_total 0"));
        assert!(text.contains("kxed_fabric_foreign_settle_total 0"));
        assert!(text.contains("kxed_fabric_placement_quorum_undersized 0"));
        assert!(text.contains("kxed_fabric_placement_silent_peers 0"));
        assert!(text.contains("kxed_fabric_placement_excluded_peers 0"));
        assert!(text.contains("kxed_fabric_peak_live_nodes 1"));
        assert!(text.contains("kxed_fabric_over_capacity 0"));
        assert!(text.contains("kxed_fabric_dial_failed_total 0"));
        assert!(text.contains("kxed_fabric_seed_resolve_failed_total 0"));
        assert!(text.contains("kxed_fabric_accept_peer_reject_total 0"));
        assert!(text.contains("kxed_fabric_silent_session_reaped_total 0"));
        assert!(text.contains("kxed_fabric_user_convergence_fanout_total 0"));
        assert!(text.contains("kxed_connections 0"));
        assert!(text.contains("kxed_fabric_credit{peer=\"00000000000000000000000000000002\"} 31"));
    }
}
