//! `accept_call` / `accept_release` 的白盒合同（docs/RESIDENT.md 第 4、6 节）：直接构造
//! 不同放置视图状态并调用泛型入口，不依赖真实网络或真实 gossip 收敛。

mod abandoned;
mod cold_capacity;
mod mailbox;
mod mailbox_bytes;
mod mailbox_release;
mod release;

use super::*;
use crate::contract::DeactivateReason;
use crate::{ResidentCtx, ResidentFuture, ResidentSettings};
use kxed_core::plugin::AppState;
use kxed_fabric::NodeId;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// 调用方预算不构成约束时使用；owner 侧仍按本机 `activate_timeout + call_timeout` 封顶。
const PATIENT: Duration = Duration::from_secs(3_600);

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
        PATIENT,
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
        PATIENT,
    )
    .await;
    // 容量满不是「不是 owner」：折成 NotOwner 会让远端调用方按同一份视图耗光
    // 重定向预算，最终得到 Unavailable 而不是可区分的 Busy。
    assert_eq!(reply, ResidentCallReply::Busy);
}

#[tokio::test]
async fn accept_notify_counts_a_full_instance_budget_as_capacity() {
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
    let outcome =
        accept_notify::<Fast>(&service, ResidentId::new("room-cold").unwrap(), call_bytes);
    assert!(matches!(
        outcome,
        NotifyOutcome::Dropped(NotifyDropReason::Capacity)
    ));
}

#[tokio::test]
async fn a_cold_activation_refused_by_an_expired_lease_is_counted() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(100)),
        AppState::default(),
        local,
    );
    placement.publish_single(local, local);
    placement.expire_lease();

    let id = ResidentId::new("room-cold").unwrap();
    assert!(matches!(
        service.route::<Fast>(&id, 0),
        Err(RouteError::Resident(ResidentError::Unavailable))
    ));
    assert_eq!(service.metrics_snapshot().activate_reject_lease_expired, 1);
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
        service.route::<Fast>(&id, 0),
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

/// owner 侧 handler 超时不能编码成 `Busy`：`Busy` 的合同是「没执行过」，调用
/// 方按它重试会把一次已经跑了一半的副作用做第二次。
struct SlowHandler;

impl Resident for SlowHandler {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.inbound-slow-handler";
    const KIND: u16 = 40_502;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(SlowHandler) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(Unit)
        })
    }
}

#[tokio::test]
async fn a_handler_timeout_is_reported_as_timeout_not_busy() {
    let local = NodeId(1);
    let settings = ResidentSettings {
        call_timeout: Duration::from_millis(50),
        ..release_settings(Duration::from_millis(100))
    };
    let (service, placement) =
        ResidentService::for_clustered_test(settings, AppState::default(), local);
    let service = Arc::new(service);
    placement.publish_single(local, local);

    let call_bytes =
        crate::wire::encode_bounded(&Unit, SlowHandler::MAX_ENCODED_CALL_BYTES).unwrap();
    let reply = accept_call::<SlowHandler>(
        &service,
        ResidentId::new("room-1").unwrap(),
        call_bytes,
        SlowHandler::MAX_ENCODED_REPLY_BYTES as u32,
        PATIENT,
    )
    .await;
    assert_eq!(reply, ResidentCallReply::Timeout);
}

/// 入站 call 落进「放置面还没算过第一次」的窗口时不能立刻回 `NotOwner`：调用
/// 方会按同一份陈旧视图耗光重定向预算，而这段窗口每次成员变化后必然出现一次。
#[tokio::test]
async fn accept_call_waits_for_priming_instead_of_reporting_not_owner() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(500)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    let call_bytes = crate::wire::encode_bounded(&Unit, Fast::MAX_ENCODED_CALL_BYTES).unwrap();
    let pending = accept_call::<Fast>(
        &service,
        ResidentId::new("room-1").unwrap(),
        call_bytes,
        Fast::MAX_ENCODED_REPLY_BYTES as u32,
        PATIENT,
    );
    let mut pending = std::pin::pin!(pending);
    assert!(futures_util::poll!(pending.as_mut()).is_pending());

    placement.publish_single(local, local);
    assert!(matches!(pending.await, ResidentCallReply::Ok(_)));
}

/// 入站 notify 的同一条判定：`Bootstrapping` 不是终局丢弃，重判交给
/// `dispatch_notify` 在等满 `primed` 之后做，这里只证明它没被折成 `Unavailable`。
#[tokio::test]
async fn accept_notify_reports_bootstrapping_instead_of_a_terminal_drop() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(100)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    let id = ResidentId::new("room-1").unwrap();
    let call_bytes = crate::wire::encode_bounded(&Unit, Fast::MAX_ENCODED_CALL_BYTES).unwrap();
    assert!(matches!(
        accept_notify::<Fast>(&service, id.clone(), call_bytes.clone()),
        NotifyOutcome::Bootstrapping
    ));
    assert_eq!(service.metrics_snapshot().notify_dropped_total, 0);

    placement.publish_single(local, local);
    assert!(matches!(
        accept_notify::<Fast>(&service, id, call_bytes),
        NotifyOutcome::Queued
    ));
    assert_eq!(service.metrics_snapshot().notify_dropped_total, 0);
}
