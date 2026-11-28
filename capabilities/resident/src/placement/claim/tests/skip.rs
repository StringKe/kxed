use super::super::*;
use super::{node, settings, skip_settings};

#[test]
fn a_view_that_only_contains_local_does_not_skip_the_probe_when_clustered() {
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now());
    let now = Instant::now();
    let view = PlacementView::build(local, &state.view(), &[(local, 1)], false, now, now);
    state.publish(view);
    // 刚加入集群且 gossip 尚未收敛的节点同样只看见自己，不能据此跳过探测。
    assert!(!can_skip_probe(&state, &settings(), now));
    assert_eq!(state.metrics().snapshot().claim_skipped, 0);
}

#[test]
fn single_process_deployments_skip_the_probe_immediately() {
    let local = node(1);
    let state = PlacementState::clustered(local, Instant::now()).single_process(true);
    let now = Instant::now();
    let view = PlacementView::build(local, &state.view(), &[(local, 1)], false, now, now);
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
        now,
    );
    state.publish(view);
    let settings = skip_settings();
    let boundary = now + claim_span(&settings);

    assert!(!can_skip_probe(
        &state,
        &settings,
        boundary - Duration::from_nanos(1)
    ));
    assert!(can_skip_probe(&state, &settings, boundary));
}

/// 接管窗口短于 [`no_handshake_floor`] 时，滞后前任仍可能在发放归属并与本机落在同一墙钟秒，必须走握手路径。
#[test]
fn skip_probe_requires_window_to_cover_agreement_ttl() {
    let local = node(1);
    let now = Instant::now();
    let state = PlacementState::clustered(local, now);
    let view = PlacementView::build(
        local,
        &state.view(),
        &[(local, 1), (node(2), 1)],
        false,
        now,
        now,
    );
    state.publish(view);
    let defaults = ResidentSettings::default();
    assert_eq!(defaults.validate(), Ok(()));
    assert_eq!(takeover_window(&defaults), Duration::from_secs(4));
    assert!(takeover_window(&defaults) < no_handshake_floor(&defaults));

    assert!(!can_skip_probe(
        &state,
        &defaults,
        now + Duration::from_secs(60)
    ));
    assert_eq!(state.metrics().snapshot().claim_skipped, 0);

    let wide = skip_settings();
    assert_eq!(no_handshake_floor(&wide), Duration::from_millis(4500));
    assert!(takeover_window(&wide) >= no_handshake_floor(&wide));
    assert!(can_skip_probe(&state, &wide, now + Duration::from_secs(60)));
    assert_eq!(state.metrics().snapshot().claim_skipped, 1);
}

#[test]
fn a_lease_lapse_restarts_the_takeover_window_even_if_the_view_never_changed() {
    let local = node(1);
    let t0 = Instant::now();
    let state = PlacementState::clustered(local, t0);
    let view = PlacementView::build(
        local,
        &state.view(),
        &[(local, 1), (node(2), 1)],
        false,
        t0,
        t0,
    );
    state.publish(view);
    let settings = skip_settings();
    let window = claim_span(&settings);
    state.refresh_lease(t0, settings.placement_lease_duration);
    assert!(can_skip_probe(&state, &settings, t0 + window));

    // 进程冻结期间视图虽未变化但租约已过期，恢复后静默窗口重新起算。
    let resumed = t0 + window + Duration::from_secs(30);
    assert!(state.lease_lapsed(resumed));
    state.refresh_lease(resumed, settings.placement_lease_duration);
    assert!(!can_skip_probe(&state, &settings, resumed));
    assert!(!can_skip_probe(
        &state,
        &settings,
        resumed + window - Duration::from_nanos(1)
    ));
    assert!(can_skip_probe(&state, &settings, resumed + window));
}

#[test]
fn observing_a_peer_permanently_disables_the_single_process_shortcut() {
    let local = node(1);
    let t0 = Instant::now();
    let state = PlacementState::clustered(local, t0).single_process(true);
    let view = PlacementView::build(local, &state.view(), &[(local, 1)], false, t0, t0);
    state.publish(view);
    assert!(can_skip_probe(&state, &skip_settings(), t0));

    // 远端成员作为对端连入后单进程前提失效，零 RTT 短路永久关闭。
    state.observe_cluster_peers();
    assert!(!can_skip_probe(&state, &skip_settings(), t0));
    let window = claim_span(&skip_settings());
    assert!(can_skip_probe(&state, &skip_settings(), t0 + window));
}

/// 进程启动后延后获得首个健康视图时，静默期从首次成功持有租约起算。
#[test]
fn the_quiet_span_starts_when_the_lease_is_first_held() {
    let local = node(1);
    let t0 = Instant::now();
    let state = PlacementState::clustered(local, t0);
    let view = PlacementView::build(local, &state.view(), &[(local, 1)], false, t0, t0);
    state.publish(view);
    let settings = skip_settings();
    let primed = t0 + Duration::from_secs(10);
    state.refresh_lease(primed, settings.placement_lease_duration);
    assert_eq!(state.ready_at(), primed);
    let span = claim_span(&settings);
    assert!(!can_skip_probe(
        &state,
        &settings,
        primed + span - Duration::from_nanos(1)
    ));
    assert!(can_skip_probe(&state, &settings, primed + span));
}

#[test]
fn the_takeover_window_is_never_shorter_than_one_fence_second() {
    let tight = ResidentSettings {
        placement_lease_renew_interval: Duration::from_millis(100),
        placement_lease_duration: Duration::from_millis(500),
        placement_claim_grace: Duration::from_millis(200),
        placement_release_timeout: Duration::from_millis(300),
        call_timeout: Duration::from_secs(2),
        deactivate_timeout: Duration::from_secs(1),
        ..ResidentSettings::default()
    };
    assert_eq!(tight.validate(), Ok(()));
    // 免握手路径依赖秒级 fence 基数递增，窗口下限固定为 1 秒。
    assert_eq!(takeover_window(&tight), Duration::from_secs(1));
    assert!(departed_hold(&tight) > FENCE_SECOND);
    assert_eq!(
        takeover_window(&settings()),
        Duration::from_secs(3) + Duration::from_secs(1)
    );
}
