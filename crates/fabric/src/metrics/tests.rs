use super::*;
use crate::types::NodeId;
use std::sync::atomic::AtomicUsize;

#[test]
fn handler_rejection_warnings_are_limited_per_kind() {
    let metrics = Metrics::default();
    assert!(metrics.warn_permit(40));
    assert!(!metrics.warn_permit(40));
    assert!(metrics.warn_permit(41));
}

/// 取到较早时刻的调用者读到别人刚写入的较晚时刻时不得 panic，也不得因回绕多放行一条。
#[test]
fn a_warn_slot_written_after_the_caller_read_its_clock_is_not_an_underflow() {
    let metrics = Metrics::default();
    assert!(metrics.warn_permit_at(40, 10_000));
    assert!(!metrics.warn_permit_at(40, 9_000));
    assert!(!metrics.warn_permit_at(40, 10_000 + WARN_INTERVAL_MS - 1));
    assert!(metrics.warn_permit_at(40, 10_000 + WARN_INTERVAL_MS));
}

#[test]
fn concurrent_warn_permits_admit_one_per_interval() {
    let metrics = Metrics::default();
    let permitted = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..2_000 {
                    if metrics.warn_permit(7) {
                        permitted.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
    });
    assert_eq!(permitted.load(Ordering::Relaxed), 1);
}

#[test]
fn only_capacity_and_routing_rejects_get_their_own_drop_reason() {
    assert_eq!(InboundDrop::from_reject(Reject::Busy), InboundDrop::Busy);
    assert_eq!(
        InboundDrop::from_reject(Reject::NoRoute),
        InboundDrop::NoRoute
    );
    assert_eq!(
        InboundDrop::from_reject(Reject::Closed),
        InboundDrop::Rejected
    );
}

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
    assert!(text.contains("kxed_fabric_mesh_tick_stall_total 0"));
    assert!(text.contains("kxed_fabric_user_convergence_fanout_total 0"));
    assert!(text.contains("kxed_connections 0"));
    assert!(text.contains("kxed_fabric_credit{peer=\"00000000000000000000000000000002\"} 31"));
}
