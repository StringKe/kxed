//! 冷激活落表前的提交点复核测试：视图 epoch、租约代次或租约有效性任一变化时，`still_owner` 均拒绝提交。

use super::*;

impl PlacementState {
    /// 测试专用：候选集不变、只换代次地重新发布视图，epoch 前进而 HRW owner 不变。
    pub(crate) fn advance_epoch(&self) {
        let now = Instant::now();
        let current = self.view();
        let generation = current.epoch() + 1;
        let candidates: Vec<_> = current
            .nodes()
            .iter()
            .map(|node| (*node, generation))
            .collect();
        let next = PlacementView::build(current.local(), &current, &candidates, false, now, now);
        self.publish(next);
    }
}

fn owning(local: NodeId) -> (PlacementState, u64) {
    let state = PlacementState::clustered(local, Instant::now());
    state.publish_single(local, local);
    let epoch = state.view().epoch();
    (state, epoch)
}

#[tokio::test(start_paused = true)]
async fn an_unchanged_view_still_owns_the_key() {
    let local = node(1);
    let (state, epoch) = owning(local);
    let generation = state.lease_generation();
    assert!(state.still_owner(&digest("room-1"), epoch, generation, Instant::now()));
}

#[tokio::test(start_paused = true)]
async fn a_candidate_set_change_revokes_the_commit() {
    let local = node(1);
    let (state, epoch) = owning(local);
    let generation = state.lease_generation();
    // 候选集新增成员推进 epoch，先前的归属判定随之失效。
    let now = Instant::now();
    let next = PlacementView::build(
        local,
        &state.view(),
        &[(local, 1), (node(2), 1)],
        false,
        now,
        now,
    );
    state.publish(next);
    assert!(state.view().epoch() > epoch);
    assert!(!state.still_owner(&digest("room-1"), epoch, generation, now));
}

#[tokio::test(start_paused = true)]
async fn a_lease_generation_bump_revokes_the_commit() {
    let local = node(1);
    let (state, epoch) = owning(local);
    let generation = state.lease_generation();
    // 冻结超过 lease_duration 再恢复：视图指纹可以完全没变，只有代次前进。
    tokio::time::advance(Duration::from_secs(3_601)).await;
    state.refresh_lease(Instant::now(), Duration::from_secs(3_600));
    assert_eq!(state.view().epoch(), epoch);
    assert!(state.lease_generation() > generation);
    assert!(!state.still_owner(&digest("room-1"), epoch, generation, Instant::now()));
}

#[tokio::test(start_paused = true)]
async fn an_expired_lease_revokes_the_commit() {
    let local = node(1);
    let (state, epoch) = owning(local);
    let generation = state.lease_generation();
    tokio::time::advance(Duration::from_secs(3_601)).await;
    assert!(!state.still_owner(&digest("room-1"), epoch, generation, Instant::now()));
}

#[test]
fn a_process_without_clustering_always_commits() {
    let state = PlacementState::disabled();
    assert!(state.still_owner(&digest("room-1"), 0, 0, Instant::now()));
}
