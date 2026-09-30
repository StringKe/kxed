//! 停用时排队调用的结局：handler 从未见过的调用必须在 `deactivate` 开始之前交回。
//! 等收尾跑完再交回，调用方的截止时刻可能先到，没执行过的调用就被报成终局 `Timeout`。

use kxed_core::plugin::AppState;
use kxed_resident::{
    DeactivateReason, Resident, ResidentCallError, ResidentCtx, ResidentFuture, ResidentId,
    ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use support::wait_until;
use tokio::sync::Notify;

mod support;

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
    const NAMESPACE: &'static str = "kxed.resident.tests.queue-drained";
    const KIND: u16 = 41_710;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Drained) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async {
            DRAINED_ENTERED.notify_one();
            DRAINED_RELEASE.notified().await;
            Ok(Unit)
        })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async {
            DRAINED_DEACTIVATING.notify_one();
            DRAINED_FINISH.notified().await;
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_call_is_answered_before_shutdown_deactivate_finishes() {
    let service = Arc::new(ResidentService::new(settings(), AppState::default()).unwrap());
    let id = ResidentId::new("room-drained").unwrap();
    let running = tokio::spawn({
        let resident = service.of::<Drained>(id.clone());
        async move { resident.call(Unit).await }
    });
    DRAINED_ENTERED.notified().await;
    let queued = tokio::spawn({
        let resident = service.of::<Drained>(id);
        async move { resident.call(Unit).await }
    });
    wait_until(
        || service.metrics_snapshot().mailbox_depth == 1,
        Duration::from_secs(5),
        "第二个调用没有排进 mailbox",
    )
    .await;

    service.drain();
    DRAINED_RELEASE.notify_one();
    assert_eq!(running.await.unwrap(), Ok(Unit));
    DRAINED_DEACTIVATING.notified().await;
    let queued = tokio::time::timeout(Duration::from_secs(5), queued)
        .await
        .expect("排队调用必须在 deactivate 结束之前得到结论")
        .unwrap();
    assert_eq!(queued, Err(ResidentCallError::Closed));
    assert_eq!(service.active(), 1, "deactivate 仍在运行");

    DRAINED_FINISH.notify_one();
    assert!(service.wait_drained(Duration::from_secs(5)).await);
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.deactivate_shutdown, 1);
    assert_eq!(snapshot.call_ok, 1);
}

static STOPPED_ENTERED: Notify = Notify::const_new();
static STOPPED_RELEASE: Notify = Notify::const_new();
static STOPPED_DEACTIVATING: Notify = Notify::const_new();
static STOPPED_FINISH: Notify = Notify::const_new();

/// 停用原因不是 `Shutdown` 时交回顺序相同：handler 自己请求停用，排在后面的调用
/// 在收尾期间拿到可重试的 `Unavailable`，而不是等收尾跑完。
struct Stopped;

impl Resident for Stopped {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.queue-stopped";
    const KIND: u16 = 41_711;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Stopped) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async move {
            STOPPED_ENTERED.notify_one();
            STOPPED_RELEASE.notified().await;
            ctx.stop();
            Ok(Unit)
        })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async {
            STOPPED_DEACTIVATING.notify_one();
            STOPPED_FINISH.notified().await;
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_call_is_handed_back_before_a_stopped_deactivate_finishes() {
    let service = Arc::new(ResidentService::new(settings(), AppState::default()).unwrap());
    let id = ResidentId::new("room-stopped").unwrap();
    let running = tokio::spawn({
        let resident = service.of::<Stopped>(id.clone());
        async move { resident.call(Unit).await }
    });
    STOPPED_ENTERED.notified().await;
    let queued = tokio::spawn({
        let resident = service.of::<Stopped>(id);
        async move { resident.call(Unit).await }
    });
    wait_until(
        || service.metrics_snapshot().mailbox_depth == 1,
        Duration::from_secs(5),
        "第二个调用没有排进 mailbox",
    )
    .await;

    STOPPED_RELEASE.notify_one();
    assert_eq!(running.await.unwrap(), Ok(Unit));
    STOPPED_DEACTIVATING.notified().await;
    let queued = tokio::time::timeout(Duration::from_secs(5), queued)
        .await
        .expect("排队调用必须在 deactivate 结束之前得到结论")
        .unwrap();
    assert_eq!(queued, Err(ResidentCallError::Unavailable));
    assert_eq!(service.active(), 1, "deactivate 仍在运行");

    STOPPED_FINISH.notify_one();
    assert!(service.wait_drained(Duration::from_secs(5)).await);
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.deactivate_stopped, 1);
    assert_eq!(snapshot.call_ok, 1);
}
