mod handshake;

use super::*;
use crate::settings::ResidentSettings;
use kxed_fabric::placement::key_digest;

fn node(id: u128) -> NodeId {
    NodeId(id)
}

fn digest(id: &str) -> [u8; 16] {
    key_digest("kxed.resident.tests.claim", id)
}

fn settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_ttl: Duration::from_secs(3),
        placement_claim_grace: Duration::from_secs(1),
        ..ResidentSettings::default()
    }
}

#[test]
fn a_view_that_only_contains_local_does_not_skip_the_probe_when_clustered() {
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now());
    let now = Instant::now();
    let view = PlacementView::build(local, &state.view(), &[(local, 1)], false, now);
    state.publish(view);
    // 刚 join、gossip 尚未收敛的进程也只看得见自己，这不是「没有前任」的证据。
    assert!(!can_skip_probe(&state, &settings(), now));
    assert_eq!(state.metrics().snapshot().claim_skipped, 0);
}

#[test]
fn single_process_deployments_skip_the_probe_immediately() {
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now()).single_process(true);
    let now = Instant::now();
    let view = PlacementView::build(local, &state.view(), &[(local, 1)], false, now);
    state.publish(view);
    assert!(can_skip_probe(&state, &settings(), now));
    assert_eq!(state.metrics().snapshot().claim_skipped, 1);
}

#[test]
fn does_not_skip_right_after_a_multi_candidate_view_changes() {
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now());
    let now = Instant::now();
    let view = PlacementView::build(
        local,
        &state.view(),
        &[(local, 1), (node(2), 1)],
        false,
        now,
    );
    state.publish(view);
    assert!(!can_skip_probe(&state, &settings(), now));
    assert_eq!(state.metrics().snapshot().claim_skipped, 0);
}

#[test]
fn skips_one_nanosecond_after_the_view_has_been_stable_long_enough() {
    let local = node(1);
    let now = Instant::now();
    let state = PlacementState::clustered(local, now);
    let view = PlacementView::build(
        local,
        &state.view(),
        &[(local, 1), (node(2), 1)],
        false,
        now,
    );
    state.publish(view);
    let settings = settings();
    let boundary = now + settings.placement_lease_ttl + settings.placement_claim_grace;

    assert!(!can_skip_probe(
        &state,
        &settings,
        boundary - Duration::from_nanos(1)
    ));
    assert!(can_skip_probe(&state, &settings, boundary));
}

#[test]
fn predecessors_are_every_current_peer_plus_recent_departures_minus_local() {
    let local = node(1);
    let t0 = Instant::now();
    let previous = PlacementView::bootstrap(local, t0);
    // node(2) 早在窗口之前离开；node(3) 在窗口内离开；node(4)/node(5) 仍在。
    let with_two = PlacementView::build(local, &previous, &[(local, 1), (node(2), 1)], false, t0);
    let long_ago = t0 + Duration::from_secs(1);
    let with_three = PlacementView::build(
        local,
        &with_two,
        &[(local, 1), (node(3), 1)],
        false,
        long_ago,
    );
    let recent = t0 + Duration::from_secs(10);
    let current = PlacementView::build(
        local,
        &with_three,
        &[(local, 1), (node(4), 1), (node(5), 1)],
        false,
        recent,
    );

    let found = predecessors(&current, local, recent - Duration::from_secs(4));
    assert!(!found.contains(&local));
    assert!(!found.contains(&node(2)), "窗口之前的离开不再是前任");
    for expected in [node(3), node(4), node(5)] {
        assert_eq!(found.iter().filter(|&&n| n == expected).count(), 1);
    }
}

#[test]
fn hrw_rank_does_not_prune_predecessors() {
    // 任何成员都可能是 join 之前那份视图的赢家，所以不能按当前 HRW 排名裁剪。
    let local = node(1);
    let t0 = Instant::now();
    let previous = PlacementView::bootstrap(local, t0);
    let nodes: Vec<(NodeId, u64)> = (1..=8).map(|id| (node(id), 1)).collect();
    let current = PlacementView::build(local, &previous, &nodes, false, t0);
    let found = predecessors(&current, local, t0);
    assert_eq!(found.len(), 7);
    let _ = digest("unused-by-predecessors");
}

#[test]
fn a_lease_lapse_restarts_the_takeover_window_even_if_the_view_never_changed() {
    let local = node(1);
    let t0 = Instant::now();
    let state = PlacementState::clustered(local, t0);
    let view = PlacementView::build(local, &state.view(), &[(local, 1), (node(2), 1)], false, t0);
    state.publish(view);
    let settings = settings();
    let window = settings.placement_lease_ttl + settings.placement_claim_grace;
    state.refresh_lease(t0, settings.placement_lease_ttl);
    assert!(can_skip_probe(&state, &settings, t0 + window));

    // 冻结期间进程什么都观察不到：视图没变，但租约已经失效过一次。
    let resumed = t0 + window + Duration::from_secs(30);
    assert!(state.lease_lapsed(resumed));
    state.refresh_lease(resumed, settings.placement_lease_ttl);
    assert!(!can_skip_probe(&state, &settings, resumed));
    assert!(!can_skip_probe(
        &state,
        &settings,
        resumed + window - Duration::from_nanos(1)
    ));
    assert!(can_skip_probe(&state, &settings, resumed + window));
}
