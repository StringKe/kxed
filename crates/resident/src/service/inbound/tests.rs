//! `accept_call` / `accept_release` 的白盒合同（设计 §5.3、§6.1）：直接构造
//! 不同放置视图状态并调用泛型入口，不依赖真实网络或真实 gossip 收敛。

use super::*;
use crate::contract::DeactivateReason;
use crate::{ResidentCtx, ResidentFuture, ResidentSettings};
use kxed_core::plugin::AppState;
use kxed_fabric::NodeId;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

struct Fast;

impl Resident for Fast {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.inbound-fast";
    const KIND: u16 = 40_500;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Fast) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }
}

/// `deactivate()` 故意比任何测试用的 `release_timeout` 更慢，用来证明
/// `accept_release` 在超时时报告 `Busy` 而不是无限等待。
struct SlowDeactivate;

impl Resident for SlowDeactivate {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.inbound-slow";
    const KIND: u16 = 40_501;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(SlowDeactivate) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async { tokio::time::sleep(Duration::from_secs(2)).await })
    }
}

fn release_settings(release_timeout: Duration) -> ResidentSettings {
    ResidentSettings {
        placement_release_timeout: release_timeout,
        call_timeout: Duration::from_secs(3),
        deactivate_timeout: Duration::from_secs(1),
        ..ResidentSettings::default()
    }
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
        accept_release::<Fast>(&service, id).await.outcome,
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
    service.of::<Fast>(id.clone()).call(Unit).await.unwrap();

    assert_eq!(
        accept_release::<Fast>(&service, id).await.outcome,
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
    service.of::<Fast>(id.clone()).call(Unit).await.unwrap();

    // 视图切换：本机不再是 owner。
    placement.publish_single(local, other);
    assert_eq!(
        accept_release::<Fast>(&service, id).await.outcome,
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
        .of::<SlowDeactivate>(id.clone())
        .call(Unit)
        .await
        .unwrap();

    placement.publish_single(local, other);
    assert_eq!(
        accept_release::<SlowDeactivate>(&service, id).await.outcome,
        ResidentReleaseOutcome::Busy
    );
}

#[tokio::test]
async fn accept_call_reports_not_owner_when_the_local_view_is_not_the_owner() {
    let local = NodeId(1);
    let other = NodeId(2);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(100)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    placement.publish_single(local, other);

    let id = ResidentId::new("room-1").unwrap();
    let call_bytes = crate::wire::encode_bounded(&Unit, Fast::MAX_ENCODED_CALL_BYTES).unwrap();
    let reply = accept_call::<Fast>(
        &service,
        id,
        call_bytes,
        Fast::MAX_ENCODED_REPLY_BYTES as u32,
    )
    .await;
    assert_eq!(reply, ResidentCallReply::NotOwner);
}

#[tokio::test]
async fn accept_call_reports_busy_when_the_instance_budget_is_exhausted() {
    let local = NodeId(1);
    let settings = ResidentSettings {
        capacity_instances: 1,
        ..release_settings(Duration::from_millis(100))
    };
    let (service, placement) =
        ResidentService::for_clustered_test(settings, AppState::default(), local);
    let service = Arc::new(service);
    placement.publish_single(local, local);
    service
        .of::<Fast>(ResidentId::new("room-holding-the-budget").unwrap())
        .call(Unit)
        .await
        .unwrap();

    let call_bytes = crate::wire::encode_bounded(&Unit, Fast::MAX_ENCODED_CALL_BYTES).unwrap();
    let reply = accept_call::<Fast>(
        &service,
        ResidentId::new("room-cold").unwrap(),
        call_bytes,
        Fast::MAX_ENCODED_REPLY_BYTES as u32,
    )
    .await;
    // 容量满不是「不是 owner」：折成 NotOwner 会让远端调用方按同一份视图耗光
    // 重定向预算，最终得到 Unavailable 而不是可区分的 Busy。
    assert_eq!(reply, ResidentCallReply::Busy);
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
    service.of::<Fast>(id.clone()).call(Unit).await.unwrap();
    let issued = service.fence().high_water();
    assert!(issued > 0);

    placement.publish_single(local, NodeId(2));
    let reply = accept_release::<Fast>(&service, id).await;
    assert_eq!(reply.outcome, ResidentReleaseOutcome::Released);
    assert_eq!(reply.fence, issued);
}

#[tokio::test]
async fn routing_a_stale_local_slot_to_a_foreign_owner_relocates_it() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(200)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("room-1").unwrap();
    service.of::<Fast>(id.clone()).call(Unit).await.unwrap();
    assert_eq!(service.active(), 1);

    // 视图切换后本机还留着一个不归自己的 slot；有界差分 sweep 未必轮得到它，
    // route() 判定 Foreign 时必须自己让出，否则它与新 owner 上的实例并存。
    placement.publish_single(local, NodeId(2));
    assert!(matches!(
        service.route::<Fast>(&id),
        Ok(RouteTarget::Foreign(_))
    ));

    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while service.active() != 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the stale slot was never relocated"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(service.metrics_snapshot().deactivate_relocated, 1);
}
