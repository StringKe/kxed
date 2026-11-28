//! `accept_call`、`accept_notify` 与 `accept_release` 白盒测试：直接构造各类放置视图状态验证入站准入与状态流转。

mod abandoned;
mod cold_capacity;
mod mailbox;
mod mailbox_bytes;
mod mailbox_release;
mod release;

use super::*;
use crate::fabric::NodeId;
use crate::resident::contract::DeactivateReason;
use crate::resident::{ResidentCtx, ResidentSettings};
use kxed_core::plugin::AppState;
use serde::{Deserialize, Serialize};
use std::time::Duration;

// 调用方预算不构成约束时使用；owner 侧仍按本机 `activate_timeout + call_timeout` 封顶。
use kxed_core::testing::UNTESTED_LEASE as PATIENT;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

struct Fast;

impl Resident for Fast {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.inbound-fast";
    const KEY: u64 = 40_500;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Fast)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
    }
}

/// `deactivate()` 耗时故意超过测试 `release_timeout`，验证 `accept_release` 超时返回 `Busy` 而非无限等待。
struct SlowDeactivate;

impl Resident for SlowDeactivate {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.inbound-slow";
    const KEY: u64 = 40_501;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(SlowDeactivate)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
    }

    async fn deactivate(&mut self, _reason: DeactivateReason, _ctx: &ResidentCtx) {
        tokio::time::sleep(Duration::from_secs(2)).await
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
    let call_bytes =
        crate::resident::wire::encode_bounded(&Unit, Fast::MAX_ENCODED_CALL_BYTES).unwrap();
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
        .resident::<Fast>(ResidentId::new("room-holding-the-budget").unwrap())
        .call(Unit)
        .await
        .unwrap();

    let call_bytes =
        crate::resident::wire::encode_bounded(&Unit, Fast::MAX_ENCODED_CALL_BYTES).unwrap();
    let reply = accept_call::<Fast>(
        &service,
        ResidentId::new("room-cold").unwrap(),
        call_bytes,
        Fast::MAX_ENCODED_REPLY_BYTES as u32,
        PATIENT,
    )
    .await;
    // 实例容量耗尽返回 `Busy` 而非 `NotOwner`，避免调用方按同一视图空耗重定向预算。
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
        .resident::<Fast>(ResidentId::new("room-holding-the-budget").unwrap())
        .call(Unit)
        .await
        .unwrap();

    let call_bytes =
        crate::resident::wire::encode_bounded(&Unit, Fast::MAX_ENCODED_CALL_BYTES).unwrap();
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
    service
        .resident::<Fast>(id.clone())
        .call(Unit)
        .await
        .unwrap();
    assert_eq!(service.active(), 1);

    // 视图切换后 `route()` 命中已失归属的本地槽位时立即主动标记 relocate，不等有界差分扫描轮转到该槽位。
    placement.publish_single(local, NodeId(2));
    assert!(matches!(
        service.route::<Fast>(&id, 0),
        Ok(RouteTarget::Foreign(_))
    ));

    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while service.active() != 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the stale slot was never relocated"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(service.metrics_snapshot().deactivate_relocated, 1);
}

/// 归属侧 `handle` 超时必须编码为 `Timeout` 而非可自动重试的 `Busy`，防止对可能已生效的调用重复执行。
struct SlowHandler;

impl Resident for SlowHandler {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.inbound-slow-handler";
    const KEY: u64 = 40_502;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(SlowHandler)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        tokio::time::sleep(Duration::from_secs(5)).await;
        Ok(Unit)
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
        crate::resident::wire::encode_bounded(&Unit, SlowHandler::MAX_ENCODED_CALL_BYTES).unwrap();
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

/// 入站 `call` 落入放置视图首次就绪窗口时等待 `primed`，避免立即返回 `NotOwner` 令调用方空耗重定向预算。
#[tokio::test]
async fn accept_call_waits_for_priming_instead_of_reporting_not_owner() {
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(
        release_settings(Duration::from_millis(500)),
        AppState::default(),
        local,
    );
    let service = Arc::new(service);
    let call_bytes =
        crate::resident::wire::encode_bounded(&Unit, Fast::MAX_ENCODED_CALL_BYTES).unwrap();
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

/// 入站 `notify` 在启动窗口返回 `Bootstrapping` 交由 `dispatch_notify` 等待就绪后重判，不直接折算为 `Unavailable` 丢弃。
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
    let call_bytes =
        crate::resident::wire::encode_bounded(&Unit, Fast::MAX_ENCODED_CALL_BYTES).unwrap();
    assert!(matches!(
        accept_notify::<Fast>(&service, id.clone(), call_bytes.clone()),
        NotifyOutcome::Bootstrapping
    ));
    assert_eq!(service.metrics_snapshot().notify_drop_total, 0);

    placement.publish_single(local, local);
    assert!(matches!(
        accept_notify::<Fast>(&service, id, call_bytes),
        NotifyOutcome::Queued
    ));
    assert_eq!(service.metrics_snapshot().notify_drop_total, 0);
}
