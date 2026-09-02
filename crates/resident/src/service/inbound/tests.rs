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
        accept_release::<Fast>(&service, id).await,
        ResidentReleaseReply::Absent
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
        accept_release::<Fast>(&service, id).await,
        ResidentReleaseReply::Retained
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
        accept_release::<Fast>(&service, id).await,
        ResidentReleaseReply::Released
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
        accept_release::<SlowDeactivate>(&service, id).await,
        ResidentReleaseReply::Busy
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
