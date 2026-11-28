//! `left_at` 有界环的合同：一个 takeover window 内离开的节点全部都要能被 `recently_left` 枚举到，否则接管握手根本不会向它们发 ask 就直接放行。

use super::*;

/// 让 `count` 个互不相同的 NodeId 依次加入再离开，全部发生在同一个窗口内。
fn churn(local: NodeId, count: u128, at: Instant) -> PlacementView {
    let mut view = PlacementView::bootstrap(local, at);
    for index in 0..count {
        let peer = node(100 + index);
        view = PlacementView::build(local, &view, &[(local, 1), (peer, 1)], false, at, at);
        view = PlacementView::build(local, &view, &[(local, 1)], false, at, at);
    }
    view
}

#[test]
fn every_node_that_left_inside_the_window_stays_reachable_for_the_handshake() {
    let local = node(1);
    let at = Instant::now();
    let view = churn(local, 33, at);
    let departed: Vec<NodeId> = view.recently_left(at).collect();
    for index in 0..33 {
        let peer = node(100 + index);
        assert!(
            departed.contains(&peer),
            "窗口内离开的 {peer:?} 不在握手目标集里"
        );
    }
    assert_eq!(view.left_at_evicted(), 0);
}

#[test]
fn records_outside_the_window_are_evicted_before_any_record_inside_it() {
    let local = node(1);
    let old = Instant::now();
    let recent = old + Duration::from_secs(10);
    // 先塞满整个环形缓冲（均为窗口外的已过期记录），再让新节点在窗口内离开。
    let stale = churn(local, 64, old);
    let peer = node(9_000);
    let with_peer = PlacementView::build(
        local,
        &stale,
        &[(local, 1), (peer, 1)],
        false,
        recent,
        recent,
    );
    let after = PlacementView::build(local, &with_peer, &[(local, 1)], false, recent, recent);

    assert_eq!(after.left_at(peer), Some(recent));
    assert_eq!(
        after.left_at_evicted(),
        0,
        "窗口外的记录被替换不算 fail-open"
    );
    assert_eq!(after.overflow_anchor(old), Some(old));
}

#[test]
fn evicting_a_record_that_is_still_inside_the_window_is_counted() {
    let local = node(1);
    let at = Instant::now();
    // 65 个离开事件全部落在窗口内：环只有 64 槽，第 65 个必然挤掉一条活记录。
    let view = churn(local, 65, at);
    assert_eq!(view.left_at_evicted(), 1);
}

/// 被挤出的前任不在 `recently_left` 枚举结果中，门控从溢出时刻起等待其持有期走完；未发生溢出时锚点保持不变。
#[test]
fn an_eviction_inside_the_window_moves_the_overflow_anchor() {
    let local = node(1);
    let ready = Instant::now();
    let at = ready + Duration::from_secs(10);
    assert_eq!(churn(local, 64, at).overflow_anchor(ready), Some(ready));

    let overflowed = churn(local, 65, at);
    assert_eq!(overflowed.overflow_anchor(ready), Some(at));
    let later = at + Duration::from_secs(1);
    assert_eq!(overflowed.overflow_anchor(later), Some(later));
}
