use super::*;

/// node(3) 在 t0 离开候选集，node(4) 在 t0 因静默被排除；当前视图在 t0 + 2s 才确认。
fn views(local: NodeId, t0: Instant) -> PlacementView {
    let previous = PlacementView::bootstrap(local, t0);
    let before = PlacementView::build(
        local,
        &previous,
        &[(local, 1), (node(3), 1), (node(4), 1)],
        false,
        t0,
        t0,
    );
    let excluded =
        PlacementView::build(local, &before, &[(local, 1)], true, t0, t0).with_excluded(&[node(4)]);
    let settled = t0 + Duration::from_secs(2);
    PlacementView::build(local, &excluded, &[(local, 1)], false, settled, settled)
        .with_excluded(&[node(4)])
}

#[test]
fn an_excluded_member_stays_a_predecessor_after_the_takeover_window() {
    let local = node(1);
    let t0 = Instant::now();
    let current = views(local, t0);
    let late = t0 + Duration::from_secs(60);
    let found = predecessors(&current, local, late - Duration::from_secs(4));
    assert!(
        found.contains(&node(4)),
        "仍在 gossip 里的前任可能还持有 key"
    );
    assert!(!found.contains(&node(3)));
}

/// 离开 gossip 的前任从离开时刻起等一个 takeover window；被排除的前任还要等本机当前视图之后的
/// 不握手下界再加一个租约寿命，否则它凭迟到的旧指纹探针仍可能在发放归属。
#[test]
fn an_excluded_predecessor_waits_past_the_current_view_before_lease_wait() {
    let local = node(1);
    let t0 = Instant::now();
    let current = views(local, t0);
    let settings = settings();
    assert_eq!(
        lease_wait_until(&current, node(3), &settings),
        Some(t0 + takeover_window(&settings))
    );
    let settled = t0 + Duration::from_secs(2);
    assert_eq!(
        lease_wait_until(&current, node(4), &settings),
        Some(settled + no_handshake_floor(&settings) + settings.placement_lease_ttl)
    );
    assert_eq!(lease_wait_until(&current, node(5), &settings), None);
}

/// 窗口宽到可以跳过握手时，视图里有被静默排除的成员也要等过它可能残留的租约。
#[test]
fn an_excluded_member_delays_the_skip_until_its_lease_has_lapsed() {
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
    )
    .with_excluded(&[node(4)]);
    state.publish(view);
    let settings = skip_settings();
    let window_end = now + takeover_window(&settings);
    let lease_end = now + no_handshake_floor(&settings) + settings.placement_lease_ttl;
    assert!(lease_end > window_end);
    assert!(!can_skip_probe(&state, &settings, window_end));
    assert!(!can_skip_probe(
        &state,
        &settings,
        lease_end - Duration::from_nanos(1)
    ));
    assert!(can_skip_probe(&state, &settings, lease_end));
}
