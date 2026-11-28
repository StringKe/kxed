//! Prometheus 文本渲染：固定低基数序列，只有 credit 带 peer 标签。

use super::{CloseReason, Metrics, ASK_REASONS, DESTS, DROP_REASONS, REASONS};
use crate::fabric::sync::atomic::{AtomicU64, Ordering};
use crate::fabric::types::NodeId;
use std::fmt::Write;

struct Scalar {
    name: &'static str,
    kind: &'static str,
    help: &'static str,
    value: fn(&Metrics) -> &AtomicU64,
}

const fn counter(
    name: &'static str,
    help: &'static str,
    value: fn(&Metrics) -> &AtomicU64,
) -> Scalar {
    Scalar {
        name,
        kind: "counter",
        help,
        value,
    }
}

const fn gauge(
    name: &'static str,
    help: &'static str,
    value: fn(&Metrics) -> &AtomicU64,
) -> Scalar {
    Scalar {
        name,
        kind: "gauge",
        help,
        value,
    }
}

#[rustfmt::skip]
const SCALARS: &[Scalar] = &[
    counter("kxed_fabric_ask_ok_total", "Fabric asks that completed with a reply.", |m| &m.ask_ok),
    counter("kxed_fabric_ask_timeout_total", "Fabric asks whose deadline expired before a reply arrived.", |m| &m.ask_timeout),
    gauge("kxed_fabric_ask_in_flight", "Outbound Fabric asks waiting for a reply.", |m| &m.ask_in_flight),
    gauge("kxed_fabric_remote_ask_in_flight", "Inbound remote asks currently executing on this node.", |m| &m.remote_ask_in_flight),
    counter("kxed_fabric_ask_cancel_send_total", "Ask cancel frames sent to peers.", |m| &m.ask_cancel_sends),
    counter("kxed_fabric_ask_cancel_receive_total", "Ask cancel frames received from peers.", |m| &m.ask_cancel_receives),
    counter("kxed_fabric_ask_cancel_unknown_total", "Received ask cancels that matched no running ask.", |m| &m.ask_cancel_unknown),
    counter("kxed_fabric_ask_cancel_queue_reject_total", "Ask cancels dropped because the cancel queue was full or closed.", |m| &m.ask_cancel_queue_reject),
    counter("kxed_fabric_ask_cancel_tombstone_evict_total", "Ask cancel tombstones evicted before their ask arrived.", |m| &m.ask_cancel_tombstone_evictions),
    gauge("kxed_fabric_ack_in_flight", "Acked tells waiting for the peer acknowledgement.", |m| &m.ack_in_flight),
    counter("kxed_fabric_ask_table_full_total", "Asks rejected because the ask table was full.", |m| &m.ask_table_full),
    counter("kxed_fabric_ack_table_full_total", "Acked tells rejected because the ack table was full.", |m| &m.ack_table_full),
    counter("kxed_fabric_ask_peer_quota_full_total", "Asks rejected because one peer used up its ask share.", |m| &m.ask_peer_quota_full),
    counter("kxed_fabric_ack_peer_quota_full_total", "Acked tells rejected because one peer used up its ack share.", |m| &m.ack_peer_quota_full),
    gauge("kxed_fabric_sessions", "Open Fabric TCP sessions.", |m| &m.sessions),
    gauge("kxed_fabric_live_nodes", "Live members in the gossip view, including this node.", |m| &m.live_nodes),
    gauge("kxed_connection_registry_entries", "Connection registry entries reported by the host runtime, including HTTP requests in progress.", |m| &m.connections),
    counter("kxed_topic_partial_busy_total", "Topic fan-outs where some but not all members were busy.", |m| &m.topic_partial_busy),
    counter("kxed_fabric_handshake_reject_total", "Inbound connections refused because all handshake slots were taken.", |m| &m.handshake_reject),
    counter("kxed_fabric_auth_reject_total", "Fabric TCP Noise handshakes rejected because the peer holds a different fabric.psk.", |m| &m.auth_reject),
    counter("kxed_fabric_gossip_auth_reject_total", "Gossip datagrams for this cluster dropped because they were sealed with a different fabric.psk.", |m| &m.gossip_auth_reject),
    counter("kxed_fabric_foreign_settle_total", "Reply or ack frames that tried to settle a request owned by another peer.", |m| &m.foreign_settle),
    gauge("kxed_fabric_placement_quorum_undersized", "1 when fabric.placement.quorum is not a majority of the peak live node count.", |m| &m.placement_quorum_undersized),
    gauge("kxed_fabric_placement_silent_peers", "Members whose placement probe has not arrived within the probe TTL.", |m| &m.placement_silent_peers),
    gauge("kxed_fabric_placement_excluded_peers", "Members excluded from placement because a quorum reported them silent.", |m| &m.placement_excluded_peers),
    gauge("kxed_fabric_peak_live_nodes", "Peak live node count; drops when a peer departs gracefully, kept after crashes and partitions.", |m| &m.peak_live_nodes),
    gauge("kxed_fabric_over_capacity", "1 when the live node count exceeds the Fabric node limit.", |m| &m.over_capacity),
    counter("kxed_fabric_dial_failure_total", "Outbound mesh dials that failed.", |m| &m.dial_failures),
    counter("kxed_fabric_seed_resolve_failure_total", "Seed lookups that failed, timed out or resolved to nothing.", |m| &m.seed_resolve_failures),
    counter("kxed_fabric_accept_handshake_failure_total", "Inbound handshakes that failed on I/O or timed out.", |m| &m.accept_handshake_failures),
    counter("kxed_fabric_accept_peer_reject_total", "Handshakes completed but refused by the admission check on either side.", |m| &m.accept_peer_reject),
    counter("kxed_fabric_hello_version_mismatch_total", "Handshakes and gossip datagrams of this cluster refused because the peer speaks another Hello version.", |m| &m.hello_version_mismatch),
    counter("kxed_fabric_cluster_consistent_mismatch_total", "Members found with a different cluster-consistent configuration digest, counted once per membership refresh while the difference lasts.", |m| &m.cluster_consistent_mismatch),
    counter("kxed_fabric_accept_error_total", "Cluster listener accept errors such as file descriptor exhaustion.", |m| &m.accept_error),
    counter("kxed_fabric_silent_session_reap_total", "Sessions closed because no placement probe arrived for too long.", |m| &m.silent_session_reaps),
    counter("kxed_fabric_mesh_tick_stall_total", "Mesh ticks delayed beyond the placement probe TTL on this node.", |m| &m.mesh_tick_stall),
    counter("kxed_fabric_user_convergence_fanout_total", "User pushes without a canonical route that fanned out to all members.", |m| &m.user_convergence_fanout),
    counter("kxed_fabric_user_convergence_suppression_total", "User pushes short-circuited to NoRoute by the per-uid fan-out limit.", |m| &m.user_convergence_suppressions),
    counter("kxed_fabric_user_convergence_acked_full_total", "Acked user pushes rejected because the convergence fan-out was full.", |m| &m.user_convergence_acked_full),
    counter("kxed_fabric_task_reject_total", "Fabric-owned task spawns refused because all task slots were taken.", |m| &m.task_reject),
    counter("kxed_fabric_task_failure_total", "Fabric-owned tasks that failed terminally.", |m| &m.task_failure),
    gauge("kxed_fabric_wire_shape_mismatch_peers", "Open sessions whose peer declared a different wire shape for at least one id; diagnostic only, frames still flow.", |m| &m.wire_shape_mismatch_peers),
];

impl Metrics {
    pub(crate) fn render(&self, credits: &[(NodeId, u32)]) -> String {
        let mut out = String::with_capacity(8192);
        render_by_dest(
            &mut out,
            "kxed_fabric_tell_ok_total",
            "Tells accepted for delivery, by destination.",
            &self.tell_ok_by_dest,
        );
        render_by_dest(
            &mut out,
            "kxed_fabric_tell_busy_total",
            "Tells rejected as Busy, by destination.",
            &self.tell_busy_by_dest,
        );
        render_labeled(
            &mut out,
            "kxed_fabric_tell_reject_total",
            "Tells rejected before delivery, by reason.",
            &REASONS,
            &self.tell_reject_by_reason,
        );
        let _ = writeln!(
            out,
            "# HELP kxed_fabric_session_close_total Fabric sessions closed, by reason."
        );
        let _ = writeln!(out, "# TYPE kxed_fabric_session_close_total counter");
        for reason in CloseReason::ALL {
            let value = self.session_closed_by_reason[reason as usize].load(Ordering::Relaxed);
            let _ = writeln!(
                out,
                "kxed_fabric_session_close_total{{reason=\"{}\"}} {value}",
                reason.label()
            );
        }
        render_labeled(
            &mut out,
            "kxed_fabric_inbound_drop_total",
            "Inbound frames dropped before or during the handler, by reason.",
            &DROP_REASONS,
            &self.inbound_drop_by_reason,
        );
        render_labeled(
            &mut out,
            "kxed_fabric_ask_reject_total",
            "Asks rejected or answered with an oversized reply, by reason.",
            &ASK_REASONS,
            &self.ask_reject_by_reason,
        );
        for scalar in SCALARS {
            let _ = writeln!(out, "# HELP {} {}", scalar.name, scalar.help);
            let _ = writeln!(out, "# TYPE {} {}", scalar.name, scalar.kind);
            let _ = writeln!(
                out,
                "{} {}",
                scalar.name,
                (scalar.value)(self).load(Ordering::Relaxed)
            );
        }
        self.keys.render(&mut out);
        let _ = writeln!(
            out,
            "# HELP kxed_fabric_credit Outbound send credit left on each open session."
        );
        let _ = writeln!(out, "# TYPE kxed_fabric_credit gauge");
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

fn render_by_dest(out: &mut String, name: &str, help: &str, values: &[AtomicU64]) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} counter");
    for (label, value) in DESTS.iter().zip(values) {
        let _ = writeln!(
            out,
            "{name}{{target=\"{label}\"}} {}",
            value.load(Ordering::Relaxed)
        );
    }
}

fn render_labeled(out: &mut String, name: &str, help: &str, labels: &[&str], values: &[AtomicU64]) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} counter");
    for (label, value) in labels.iter().zip(values) {
        let _ = writeln!(
            out,
            "{name}{{reason=\"{label}\"}} {}",
            value.load(Ordering::Relaxed)
        );
    }
}
