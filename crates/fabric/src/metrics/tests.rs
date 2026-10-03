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

/// 已认证对端持续发伪造结算时每帧都计数，warn 每个窗口只留一条并带上被降级的条数。
#[test]
fn repeated_foreign_settlements_warn_once_per_window_and_count_every_frame() {
    let metrics = Metrics::default();
    let now = Instant::now();
    assert_eq!(metrics.record_foreign_settle(now), Some(0));
    for _ in 0..4 {
        assert_eq!(metrics.record_foreign_settle(now), None);
    }
    assert_eq!(metrics.foreign_settle.load(Ordering::Relaxed), 5);
    assert_eq!(metrics.record_foreign_settle(now + WARN_INTERVAL), Some(4));
    assert_eq!(metrics.foreign_settle.load(Ordering::Relaxed), 6);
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

/// 每个 family 都先有 HELP 再有 TYPE，样本行只属于已声明的 family。
#[test]
fn every_rendered_family_carries_help_and_type() {
    let text = Metrics::default().render(&[(NodeId(2), 31)]);
    let mut declared = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix("# HELP ") {
            let name = rest.split_once(' ').expect("HELP text").0;
            let next = lines.next().expect("TYPE after HELP");
            assert!(next.starts_with(&format!("# TYPE {name} ")), "{next}");
            declared.push(name.to_owned());
        } else {
            assert!(!line.starts_with('#'), "TYPE without HELP: {line}");
            let family = line.split(['{', ' ']).next().unwrap();
            assert_eq!(Some(family), declared.last().map(String::as_str), "{line}");
        }
    }
    let mut unique = declared.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), declared.len());
}

#[tokio::test]
async fn psk_configured_gauge_reports_whether_the_mesh_is_authenticated() {
    let plain = crate::FabricHandle::boot(
        crate::FabricConfig::with_ephemeral_ports().expect("plain config"),
        std::sync::Arc::new(crate::EchoHandler),
    )
    .await
    .expect("plain fabric");
    assert!(plain
        .render_metrics()
        .contains("kxed_fabric_psk_configured 0\n"));
    plain.shutdown().await;

    let mut config = crate::FabricConfig::with_ephemeral_ports().expect("psk config");
    config.psk = Some(kxed_core::SecretString::from(
        "p".repeat(crate::MIN_PSK_BYTES),
    ));
    let authenticated = crate::FabricHandle::boot(config, std::sync::Arc::new(crate::EchoHandler))
        .await
        .expect("psk fabric");
    assert!(authenticated
        .render_metrics()
        .contains("kxed_fabric_psk_configured 1\n"));
    authenticated.shutdown().await;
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
