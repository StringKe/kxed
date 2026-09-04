use crate::types::{Dest, NodeId, Reject};
use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering};

const DESTS: [&str; 4] = ["local", "node", "user", "topic"];
const REASONS: [&str; 5] = ["busy", "closed", "peer_dead", "no_route", "too_large"];

pub struct Metrics {
    pub tell_ok: AtomicU64,
    pub tell_busy: AtomicU64,
    pub tell_reject: AtomicU64,
    pub ask_ok: AtomicU64,
    pub ask_timeout: AtomicU64,
    pub ask_inflight: AtomicU64,
    pub remote_ask_inflight: AtomicU64,
    pub ask_cancel_sent: AtomicU64,
    pub ask_cancel_received: AtomicU64,
    pub ask_cancel_unknown: AtomicU64,
    pub ask_cancel_queue_reject: AtomicU64,
    pub ask_cancel_tombstone_evicted: AtomicU64,
    pub ack_inflight: AtomicU64,
    pub inbound_drop: AtomicU64,
    pub sessions: AtomicU64,
    pub live_nodes: AtomicU64,
    pub connections: AtomicU64,
    pub topic_partial_busy: AtomicU64,
    pub handshake_reject: AtomicU64,
    pub auth_reject: AtomicU64,
    pub gossip_auth_reject: AtomicU64,
    pub foreign_settle: AtomicU64,
    pub placement_quorum_undersized: AtomicU64,
    pub task_reject: AtomicU64,
    pub task_failure: AtomicU64,
    tell_ok_by_dest: [AtomicU64; 4],
    tell_busy_by_dest: [AtomicU64; 4],
    tell_reject_by_reason: [AtomicU64; 5],
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            tell_ok: AtomicU64::new(0),
            tell_busy: AtomicU64::new(0),
            tell_reject: AtomicU64::new(0),
            ask_ok: AtomicU64::new(0),
            ask_timeout: AtomicU64::new(0),
            ask_inflight: AtomicU64::new(0),
            remote_ask_inflight: AtomicU64::new(0),
            ask_cancel_sent: AtomicU64::new(0),
            ask_cancel_received: AtomicU64::new(0),
            ask_cancel_unknown: AtomicU64::new(0),
            ask_cancel_queue_reject: AtomicU64::new(0),
            ask_cancel_tombstone_evicted: AtomicU64::new(0),
            ack_inflight: AtomicU64::new(0),
            inbound_drop: AtomicU64::new(0),
            sessions: AtomicU64::new(0),
            live_nodes: AtomicU64::new(1),
            connections: AtomicU64::new(0),
            topic_partial_busy: AtomicU64::new(0),
            handshake_reject: AtomicU64::new(0),
            auth_reject: AtomicU64::new(0),
            gossip_auth_reject: AtomicU64::new(0),
            foreign_settle: AtomicU64::new(0),
            placement_quorum_undersized: AtomicU64::new(0),
            task_reject: AtomicU64::new(0),
            task_failure: AtomicU64::new(0),
            tell_ok_by_dest: std::array::from_fn(|_| AtomicU64::new(0)),
            tell_busy_by_dest: std::array::from_fn(|_| AtomicU64::new(0)),
            tell_reject_by_reason: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }
}

impl Metrics {
    pub fn record_tell_ok(&self, dest: &Dest) {
        self.tell_ok.fetch_add(1, Ordering::Relaxed);
        self.tell_ok_by_dest[dest_index(dest)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_tell_busy(&self, dest: &Dest) {
        self.tell_busy.fetch_add(1, Ordering::Relaxed);
        self.tell_busy_by_dest[dest_index(dest)].fetch_add(1, Ordering::Relaxed);
        self.record_reject(Reject::Busy);
    }

    pub fn record_reject(&self, reject: Reject) {
        self.tell_reject.fetch_add(1, Ordering::Relaxed);
        self.tell_reject_by_reason[reject_index(reject)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn set_ask_inflight(&self, value: usize) {
        self.ask_inflight.store(value as u64, Ordering::Relaxed);
    }

    pub fn set_ack_inflight(&self, value: usize) {
        self.ack_inflight.store(value as u64, Ordering::Relaxed);
    }

    pub fn set_remote_ask_inflight(&self, value: usize) {
        self.remote_ask_inflight
            .store(value as u64, Ordering::Relaxed);
    }

    pub fn render(&self, credits: &[(NodeId, u32)]) -> String {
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
            "kxed_fabric_inbound_drop_total",
            "counter",
            &self.inbound_drop,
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

fn render_scalar(out: &mut String, name: &str, kind: &str, value: &AtomicU64) {
    let _ = writeln!(out, "# TYPE {name} {kind}");
    let _ = writeln!(out, "{name} {}", value.load(Ordering::Relaxed));
}

fn dest_index(dest: &Dest) -> usize {
    match dest {
        Dest::Local => 0,
        Dest::Node(_) => 1,
        Dest::User(_) => 2,
        Dest::Topic(_) => 3,
    }
}

fn reject_index(reject: Reject) -> usize {
    match reject {
        Reject::Busy => 0,
        Reject::Closed => 1,
        Reject::PeerDead => 2,
        Reject::NoRoute => 3,
        Reject::TooLarge => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prometheus_has_required_fabric_series() {
        let metrics = Metrics::default();
        metrics.record_tell_ok(&Dest::Local);
        metrics.record_tell_busy(&Dest::Node(NodeId(2)));
        let text = metrics.render(&[(NodeId(2), 31)]);
        assert!(text.contains("kxed_fabric_tell_ok_total{dest=\"local\"} 1"));
        assert!(text.contains("kxed_fabric_tell_busy_total{dest=\"node\"} 1"));
        assert!(text.contains("kxed_fabric_tell_reject_total{reason=\"busy\"} 1"));
        assert!(text.contains("kxed_fabric_inbound_drop_total 0"));
        assert!(text.contains("kxed_fabric_remote_ask_inflight 0"));
        assert!(text.contains("kxed_fabric_ask_cancel_sent_total 0"));
        assert!(text.contains("kxed_fabric_ask_cancel_received_total 0"));
        assert!(text.contains("kxed_fabric_ask_cancel_unknown_total 0"));
        assert!(text.contains("kxed_fabric_ask_cancel_queue_reject_total 0"));
        assert!(text.contains("kxed_fabric_ask_cancel_tombstone_evicted_total 0"));
        assert!(text.contains("kxed_fabric_gossip_auth_reject_total 0"));
        assert!(text.contains("kxed_fabric_foreign_settle_total 0"));
        assert!(text.contains("kxed_fabric_placement_quorum_undersized 0"));
        assert!(text.contains("kxed_connections 0"));
        assert!(text.contains("kxed_fabric_credit{peer=\"00000000000000000000000000000002\"} 31"));
    }
}
