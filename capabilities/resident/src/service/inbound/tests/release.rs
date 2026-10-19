//! `accept_release` 的四种结局（docs/RESIDENT.md 第 6 节）：没有 slot 且本机视图也不再判自己
//! 是 owner 才是 `Absent`，仍自认 owner 或请求方不是视图判定的接任者一律 `Retained`。

use super::*;
use crate::table::ResidentKey;

/// 用例里视图让出时的接任者，与 `publish_single(local, NodeId(2))` 一致。
const TAKER: Option<NodeId> = Some(NodeId(2));

/// 持有组 PSK 的任意成员都能发 release；只有本机视图判定的接任者能停掉活跃实体。
#[tokio::test]
async fn a_release_from_a_node_other_than_the_taker_keeps_the_entity_active() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(200)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("room-1").unwrap();
    service
        .resident::<Fast>(id.clone())
        .call(Unit)
        .await
        .unwrap();
    placement.publish_single(local, NodeId(2));

    for forged in [Some(NodeId(3)), Some(local), None] {
        let reply = accept_release::<Fast>(&service, id.clone(), forged).await;
        assert_eq!(reply.outcome, ResidentReleaseOutcome::Retained);
        assert_eq!(service.active(), 1);
    }
    assert_eq!(service.metrics_snapshot().release_retained, 3);

    let reply = accept_release::<Fast>(&service, id, TAKER).await;
    assert_eq!(reply.outcome, ResidentReleaseOutcome::Released);
    assert_eq!(service.active(), 0);
}

#[tokio::test]
async fn accept_release_reports_absent_without_a_local_slot() {
    let (service, _placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(100)),
        AppState::default(),
        NodeId(1),
    );
    let service = Arc::new(service);
    let id = ResidentId::new("room-1").unwrap();
    assert_eq!(
        accept_release::<Fast>(&service, id, TAKER).await.outcome,
        ResidentReleaseOutcome::Absent
    );
}

#[tokio::test]
async fn accept_release_retains_when_the_local_view_still_says_owner() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(100)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("room-1").unwrap();
    service
        .resident::<Fast>(id.clone())
        .call(Unit)
        .await
        .unwrap();

    assert_eq!(
        accept_release::<Fast>(&service, id, TAKER).await.outcome,
        ResidentReleaseOutcome::Retained
    );
}

#[tokio::test]
async fn accept_release_reports_released_once_deactivation_completes_in_time() {
    let local = NodeId(1);
    let other = NodeId(2);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(200)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("room-1").unwrap();
    service
        .resident::<Fast>(id.clone())
        .call(Unit)
        .await
        .unwrap();

    // 视图切换：本机不再是 owner。
    placement.publish_single(local, other);
    assert_eq!(
        accept_release::<Fast>(&service, id, TAKER).await.outcome,
        ResidentReleaseOutcome::Released
    );
}

#[tokio::test]
async fn accept_release_reports_busy_when_deactivation_does_not_finish_in_time() {
    let local = NodeId(1);
    let other = NodeId(2);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(50)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("room-1").unwrap();
    service
        .resident::<SlowDeactivate>(id.clone())
        .call(Unit)
        .await
        .unwrap();

    placement.publish_single(local, other);
    assert_eq!(
        accept_release::<SlowDeactivate>(&service, id, TAKER)
            .await
            .outcome,
        ResidentReleaseOutcome::Busy
    );
}

#[tokio::test]
async fn release_replies_carry_the_local_fence_high_water() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(200)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("room-1").unwrap();
    service
        .resident::<Fast>(id.clone())
        .call(Unit)
        .await
        .unwrap();
    let issued = service.fence().high_water();
    assert!(issued > 0);

    placement.publish_single(local, NodeId(2));
    let reply = accept_release::<Fast>(&service, id, TAKER).await;
    assert_eq!(reply.outcome, ResidentReleaseOutcome::Released);
    assert_eq!(reply.fence, issued);
}

/// 没有 slot 不等于「不是 owner」：本机可能只是还没冷激活。回 `Absent` 会让
/// 接管方的门控立刻放行，而本机随时可以自己把这个 key 激活起来。
#[tokio::test]
async fn accept_release_refuses_when_the_local_view_still_owns_a_cold_key() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(100)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    placement.publish_single(local, local);

    let reply =
        accept_release::<Fast>(&service, ResidentId::new("room-cold").unwrap(), TAKER).await;
    assert_eq!(reply.outcome, ResidentReleaseOutcome::Retained);
    // 复核是纯查询：它绝不能顺手把这个 key 冷激活起来。
    assert_eq!(service.active(), 0);
    assert_eq!(service.metrics_snapshot().release_retained, 1);
}

/// 查表未命中后、判定视图前，本机按旧视图激活了该 key 并发布让出它的新视图：
/// 回 `Absent` 会让接管方在本机 slot 仍在时激活，形成双 owner。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accept_release_never_reports_absent_while_a_slot_activated_under_an_older_view_exists() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(100)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("room-race").unwrap();
    let racer = service.clone();
    let racing_id = id.clone();
    service.table().on_next_miss(move || {
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current()
                .block_on(racer.resident::<Fast>(racing_id).call(Unit))
                .unwrap();
        });
        placement.publish_single(local, NodeId(2));
    });

    let reply = accept_release::<Fast>(&service, id.clone(), TAKER).await;
    let key = ResidentKey {
        kind: Fast::KEY,
        id: id.clone(),
    };
    let digest = id.digest::<Fast>();
    let slot_left = service.table().get(&key, &digest).is_some();
    assert!(
        reply.outcome != ResidentReleaseOutcome::Absent || !slot_left,
        "released as Absent while the local slot is still active"
    );
}

/// 解不开的请求不知道问的是哪个实体；回 `Absent` 会让接管方在本机 slot 仍在时冷激活。
#[tokio::test]
async fn an_undecodable_release_request_is_not_reported_as_cleared() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(100)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    placement.publish_single(local, local);
    service
        .resident::<Fast>(ResidentId::new("room-held").unwrap())
        .call(Unit)
        .await
        .unwrap();
    placement.publish_single(local, NodeId(2));

    let bytes = dispatch_release(service.clone(), TAKER, Bytes::new()).await;
    let reply: ResidentReleaseReply = wire::decode_bounded(&bytes).unwrap();
    assert_eq!(reply.outcome, ResidentReleaseOutcome::Busy);
    assert_eq!(reply.fence, service.fence().high_water());
}

#[tokio::test]
async fn accept_release_still_reports_absent_when_the_key_belongs_elsewhere() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(100)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    placement.publish_single(local, NodeId(2));

    let reply =
        accept_release::<Fast>(&service, ResidentId::new("room-cold").unwrap(), TAKER).await;
    assert_eq!(reply.outcome, ResidentReleaseOutcome::Absent);
    assert_eq!(service.metrics_snapshot().release_absent, 1);
}

/// 停止接纳之后本机不会再冷激活任何 key，视图仍判本机是 owner 也不能再回 `Retained`，
/// 否则接管方要一直重试到本进程退出。
#[tokio::test]
async fn a_draining_owner_reports_absent_for_a_cold_key_its_view_still_owns() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(100)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    placement.publish_single(local, local);
    service.begin_drain();

    let id = ResidentId::new("room-cold").unwrap();
    let reply = accept_release::<Fast>(&service, id.clone(), TAKER).await;
    assert_eq!(reply.outcome, ResidentReleaseOutcome::Absent);
    assert_eq!(reply.fence, service.fence().high_water());
    assert!(service.route::<Fast>(&id, 0).is_err());
    assert_eq!(service.active(), 0);
}

/// `begin_drain` 与 `drain` 之间已激活实体继续服务，视图仍判本机是 owner 时照旧拒绝释放。
#[tokio::test]
async fn an_owner_between_begin_drain_and_drain_still_retains_an_active_slot() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(100)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("room-1").unwrap();
    service
        .resident::<Fast>(id.clone())
        .call(Unit)
        .await
        .unwrap();
    service.begin_drain();

    let reply = accept_release::<Fast>(&service, id, TAKER).await;
    assert_eq!(reply.outcome, ResidentReleaseOutcome::Retained);
    assert_eq!(service.active(), 1);
}

/// drain 之后视图冻结在「本机是 owner」：停用中的 slot 等它真正离开表再回
/// `Released`，fence 覆盖本机为它发放过的最后一个值。
#[tokio::test]
async fn a_closed_owner_releases_its_slot_despite_a_frozen_view() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(500)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("room-1").unwrap();
    service
        .resident::<Fast>(id.clone())
        .call(Unit)
        .await
        .unwrap();
    let issued = service.fence().high_water();
    service.drain();

    let reply = accept_release::<Fast>(&service, id, TAKER).await;
    assert_eq!(reply.outcome, ResidentReleaseOutcome::Released);
    assert_eq!(reply.fence, issued);
    assert_eq!(service.active(), 0);
    assert_eq!(service.metrics_snapshot().deactivate_relocated, 0);
}
