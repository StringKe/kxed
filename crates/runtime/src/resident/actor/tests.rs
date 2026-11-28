//! 让出信号优先级与租约兜底测试：迁移信号优先于邮箱中排队的请求生效，且进程冻结导致租约过期后拒绝执行排队调用。

use super::{CallReply, Envelope, PendingCall};
use crate::fabric::NodeId;
use crate::resident::contract::{Resident, ResidentCtx};
use crate::resident::error::ResidentCallError;
use crate::resident::service::RouteTarget;
use crate::resident::{ResidentId, ResidentService, ResidentSettings};
use futures_util::FutureExt;
use kxed_core::plugin::AppState;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{oneshot, Notify};

const QUEUED: u64 = 8;

/// 第一次调用停在这里，测试因此能在 actor 忙着的时候把邮箱塞满。
static ENTERED: AtomicUsize = AtomicUsize::new(0);
static GATE: Notify = Notify::const_new();

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

struct Gated;

impl Resident for Gated {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.actor-gated";
    const KEY: u64 = 40_800;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Gated)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        if ENTERED.fetch_add(1, Ordering::SeqCst) == 0 {
            GATE.notified().await;
        }
        Ok(Unit)
    }
}

fn settings() -> ResidentSettings {
    ResidentSettings {
        call_timeout: Duration::from_secs(3),
        deactivate_timeout: Duration::from_secs(1),
        ..ResidentSettings::default()
    }
}

#[tokio::test]
async fn a_relocate_signal_wins_over_a_mailbox_that_still_has_queued_work() {
    let local = NodeId(1);
    let (service, placement) =
        ResidentService::for_clustered_test(settings(), AppState::default(), local);
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("room-1").unwrap();

    let gated = tokio::spawn({
        let service = service.clone();
        let id = id.clone();
        async move { service.resident::<Gated>(id).call(Unit).await }
    });
    while ENTERED.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    for _ in 0..QUEUED {
        service
            .resident::<Gated>(id.clone())
            .notify(Unit)
            .await
            .expect("mailbox accepts the notify");
    }

    // `route()` 判定 `Foreign` 时标记 relocate，随后放行在途调用，使主循环唤醒时同时面对迁移信号与非空邮箱。
    placement.publish_single(local, NodeId(2));
    assert!(matches!(
        service.route::<Gated>(&id, 0),
        Ok(RouteTarget::Foreign(_))
    ));
    GATE.notify_one();
    gated
        .await
        .expect("gated call task")
        .expect("the gated call still gets its reply");

    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while service.active() != 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "relocate 信号没有让实例退出"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.deactivate_relocated, 1);
    assert_eq!(snapshot.call_ok, 1, "让出之后不应再消费排队的调用");
    assert_eq!(snapshot.mailbox_drop_total, QUEUED);
}

static BUSY_ENTERED: Notify = Notify::const_new();
static BUSY_GATE: Notify = Notify::const_new();

struct Busy;

impl Resident for Busy {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.actor-busy";
    const KEY: u64 = 40_804;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Busy)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        BUSY_ENTERED.notify_one();
        BUSY_GATE.notified().await;
        Ok(Unit)
    }
}

/// `drain` 撤销归属时若在途 `handle` 正在执行，主循环顶部的归属失效分支仍须将停用原因记为 `Shutdown`。
#[tokio::test]
async fn a_busy_actor_deactivates_with_shutdown_when_the_service_drains() {
    let local = NodeId(1);
    let (service, placement) =
        ResidentService::for_clustered_test(settings(), AppState::default(), local);
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let busy = tokio::spawn({
        let service = service.clone();
        let id = ResidentId::new("room-busy").unwrap();
        async move { service.resident::<Busy>(id).call(Unit).await }
    });
    BUSY_ENTERED.notified().await;

    service.drain();
    BUSY_GATE.notify_one();
    busy.await
        .expect("busy call task")
        .expect("the in-flight call still gets its reply");

    assert!(
        service.wait_drained(kxed_core::testing::EVENT_LIMIT).await,
        "drain 之后实体没有停用"
    );
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.deactivate_shutdown, 1);
    assert_eq!(snapshot.deactivate_relocated, 0);
}

static PLAIN_HANDLED: AtomicUsize = AtomicUsize::new(0);

struct Plain;

impl Resident for Plain {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.actor-plain";
    const KEY: u64 = 40_803;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Plain)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        PLAIN_HANDLED.fetch_add(1, Ordering::SeqCst);
        Ok(Unit)
    }
}

/// 投递与出队之间若租约自然过期，排队调用必须退回 `Unavailable` 而不进入 `handle`，且本次激活以 `Relocated` 停用。
#[tokio::test]
async fn queued_call_after_lease_lapse_is_rejected_not_executed() {
    let local = NodeId(1);
    let (service, placement) =
        ResidentService::for_clustered_test(settings(), AppState::default(), local);
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("room-lapse").unwrap();
    assert_eq!(
        service.resident::<Plain>(id.clone()).call(Unit).await,
        Ok(Unit)
    );
    assert_eq!(PLAIN_HANDLED.load(Ordering::SeqCst), 1);

    let Ok(RouteTarget::Local(handle, _budget)) = service.route::<Plain>(&id, 0) else {
        panic!("本机必须是这个 key 的 owner");
    };
    placement.expire_lease();
    let (reply, answered) = oneshot::channel();
    handle
        .inbox
        .send(Box::new(Envelope::<Plain>::Call(PendingCall::new(
            Unit, reply,
        ))))
        .await
        .expect("邮箱仍然接收投递");

    assert!(matches!(
        answered.await.expect("actor 必须给出结论"),
        CallReply::Returned(ResidentCallError::Unavailable, Unit)
    ));
    assert_eq!(
        PLAIN_HANDLED.load(Ordering::SeqCst),
        1,
        "租约失效后不得再执行已排队的调用"
    );
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while service.active() != 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "租约失效后实体没有停用"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(service.metrics_snapshot().deactivate_relocated, 1);
}

static RETRIED_ACTIVATIONS: AtomicUsize = AtomicUsize::new(0);
static RETRIED_HANDLED: AtomicUsize = AtomicUsize::new(0);

struct Retried;

impl Resident for Retried {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.actor-retried";
    const KEY: u64 = 40_805;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        RETRIED_ACTIVATIONS.fetch_add(1, Ordering::SeqCst);
        Ok(Retried)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        RETRIED_HANDLED.fetch_add(1, Ordering::SeqCst);
        Ok(Unit)
    }
}

/// 排在 `Stop` 之后的调用尚未执行，停用排空将其退回后由 `ResidentRef::call` 自动在重新激活的实例上重试。
#[tokio::test]
async fn a_call_queued_behind_a_stop_is_retried_on_a_fresh_activation() {
    let local = NodeId(1);
    let (service, placement) =
        ResidentService::for_clustered_test(settings(), AppState::default(), local);
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let resident = service.resident::<Retried>(ResidentId::new("room-retried").unwrap());
    assert_eq!(resident.call(Unit).await, Ok(Unit));

    // current_thread 运行时里 actor 要等本 task 让出才运行，Stop 与随后的 Call 因此按序排进同一个邮箱。
    assert!(resident.stop().now_or_never().is_none());
    assert_eq!(resident.call(Unit).await, Ok(Unit));
    assert_eq!(RETRIED_ACTIVATIONS.load(Ordering::SeqCst), 2);
    assert_eq!(RETRIED_HANDLED.load(Ordering::SeqCst), 2);
    assert_eq!(service.metrics_snapshot().deactivate_stopped, 1);
}
