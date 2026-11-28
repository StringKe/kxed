//! 停用时排队调用的结局：handler 从未见过的调用必须在 `deactivate` 开始之前交回。
//! 等收尾跑完再交回，调用方的截止时刻可能先到，没执行过的调用就被报成终局 `Timeout`。

use kxed_core::plugin::AppState;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::resident::{
    DeactivateReason, Resident, ResidentCallError, ResidentCtx, ResidentId, ResidentService,
    ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

use crate::support::wait_until;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

/// 收尾时限取满量程：交回必须来自停用顺序，而不是 `deactivate_timeout` 到期。
fn settings() -> ResidentSettings {
    ResidentSettings {
        call_timeout: Duration::from_secs(30),
        deactivate_timeout: Duration::from_secs(30),
        idle_timeout: Duration::ZERO,
        ..ResidentSettings::default()
    }
}

static DRAINED_ENTERED: Notify = Notify::const_new();
static DRAINED_RELEASE: Notify = Notify::const_new();
static DRAINED_DEACTIVATING: Notify = Notify::const_new();
static DRAINED_FINISH: Notify = Notify::const_new();

struct Drained;

impl Resident for Drained {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.queue-drained";
    const KEY: u64 = 41_710;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Drained)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        DRAINED_ENTERED.notify_one();
        DRAINED_RELEASE.notified().await;
        Ok(Unit)
    }

    async fn deactivate(&mut self, _reason: DeactivateReason, _ctx: &ResidentCtx) {
        DRAINED_DEACTIVATING.notify_one();
        DRAINED_FINISH.notified().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_call_is_answered_before_shutdown_deactivate_finishes() {
    let service = Arc::new(ResidentService::new(settings(), AppState::default()).unwrap());
    let id = ResidentId::new("room-drained").unwrap();
    let running = tokio::spawn({
        let resident = service.resident::<Drained>(id.clone());
        async move { resident.call(Unit).await }
    });
    DRAINED_ENTERED.notified().await;
    let queued = tokio::spawn({
        let resident = service.resident::<Drained>(id);
        async move { resident.call(Unit).await }
    });
    wait_until(
        || service.metrics_snapshot().mailbox_depth == 1,
        "第二个调用没有排进 mailbox",
    )
    .await;

    service.drain();
    DRAINED_RELEASE.notify_one();
    assert_eq!(running.await.unwrap(), Ok(Unit));
    DRAINED_DEACTIVATING.notified().await;
    let queued = tokio::time::timeout(EVENT_LIMIT, queued)
        .await
        .expect("排队调用必须在 deactivate 结束之前得到结论")
        .unwrap();
    assert_eq!(queued, Err(ResidentCallError::Closed));
    assert_eq!(service.active(), 1, "deactivate 仍在运行");

    DRAINED_FINISH.notify_one();
    assert!(service.wait_drained(EVENT_LIMIT).await);
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.deactivate_shutdown, 1);
    assert_eq!(snapshot.call_ok, 1);
}

static STOPPED_ENTERED: Notify = Notify::const_new();
static STOPPED_RELEASE: Notify = Notify::const_new();
static STOPPED_DEACTIVATING: Notify = Notify::const_new();
static STOPPED_FINISH: Notify = Notify::const_new();

/// 非 `Shutdown` 停用的交回顺序一致：`handle` 主动调用 `ctx.stop()` 后，排队调用在 `deactivate` 期间立即收到可重试的 `Unavailable`。
struct Stopped;

impl Resident for Stopped {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.queue-stopped";
    const KEY: u64 = 41_711;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Stopped)
    }

    async fn handle(&mut self, _call: Unit, ctx: &ResidentCtx) -> Result<Unit, Unit> {
        STOPPED_ENTERED.notify_one();
        STOPPED_RELEASE.notified().await;
        ctx.stop();
        Ok(Unit)
    }

    async fn deactivate(&mut self, _reason: DeactivateReason, _ctx: &ResidentCtx) {
        STOPPED_DEACTIVATING.notify_one();
        STOPPED_FINISH.notified().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_call_is_handed_back_before_a_stopped_deactivate_finishes() {
    let service = Arc::new(ResidentService::new(settings(), AppState::default()).unwrap());
    let id = ResidentId::new("room-stopped").unwrap();
    let running = tokio::spawn({
        let resident = service.resident::<Stopped>(id.clone());
        async move { resident.call(Unit).await }
    });
    STOPPED_ENTERED.notified().await;
    let queued = tokio::spawn({
        let resident = service.resident::<Stopped>(id);
        async move { resident.call(Unit).await }
    });
    wait_until(
        || service.metrics_snapshot().mailbox_depth == 1,
        "第二个调用没有排进 mailbox",
    )
    .await;

    STOPPED_RELEASE.notify_one();
    assert_eq!(running.await.unwrap(), Ok(Unit));
    STOPPED_DEACTIVATING.notified().await;
    let queued = tokio::time::timeout(EVENT_LIMIT, queued)
        .await
        .expect("排队调用必须在 deactivate 结束之前得到结论")
        .unwrap();
    assert_eq!(queued, Err(ResidentCallError::Unavailable));
    assert_eq!(service.active(), 1, "deactivate 仍在运行");

    STOPPED_FINISH.notify_one();
    assert!(service.wait_drained(EVENT_LIMIT).await);
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.deactivate_stopped, 1);
    assert_eq!(snapshot.call_ok, 1);
}
