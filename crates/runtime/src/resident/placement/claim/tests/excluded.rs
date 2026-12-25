use super::*;

/// node(3) 在 t0 离开候选集，node(4) 在 t0 因静默被排除，两者都发生在 degraded 视图里；本机在 t0 + 2s 才得到非 degraded 视图。
fn views(local: NodeId, t0: Instant) -> (PlacementView, PlacementView) {
    let previous = PlacementView::bootstrap(local, t0);
    let before = PlacementView::build(
        local,
        &previous,
        &[(local, 1), (node(3), 1), (node(4), 1)],
        false,
        t0,
        t0,
    );
    let degraded =
        PlacementView::build(local, &before, &[(local, 1)], true, t0, t0).with_excluded(&[node(4)]);
    let settled = t0 + Duration::from_secs(2);
    let current = PlacementView::build(local, &degraded, &[(local, 1)], false, settled, settled)
        .with_excluded(&[node(4)]);
    (degraded, current)
}

#[test]
fn an_excluded_member_stays_a_predecessor_after_the_takeover_window() {
    let local = node(1);
    let t0 = Instant::now();
    let (_, current) = views(local, t0);
    let late = t0 + Duration::from_secs(60);
    let found = predecessors(&current, local, late - Duration::from_secs(4));
    assert!(
        found.contains(&node(4)),
        "仍在 gossip 里的前任可能还持有 key"
    );
    assert!(!found.contains(&node(3)));
}

/// degraded 视图里的离开没有 quorum 背书，不能开始等待；两类前任都从本机第一次确认离开的非 degraded 视图起等 [`departed_hold`]。
#[test]
fn departed_and_excluded_predecessors_wait_from_the_confirming_view() {
    let local = node(1);
    let t0 = Instant::now();
    let (degraded, current) = views(local, t0);
    let settings = settings();
    for predecessor in [node(3), node(4)] {
        assert_eq!(lease_wait_until(&degraded, predecessor, &settings), None);
        assert!(
            predecessors(&degraded, local, t0 + Duration::from_secs(60)).contains(&predecessor)
        );
    }
    let settled = t0 + Duration::from_secs(2);
    for predecessor in [node(3), node(4)] {
        assert_eq!(
            lease_wait_until(&current, predecessor, &settings),
            Some(settled + departed_hold(&settings))
        );
    }
    assert_eq!(lease_wait_until(&current, node(5), &settings), None);
}
