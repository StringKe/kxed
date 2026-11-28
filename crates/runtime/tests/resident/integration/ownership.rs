//! 归属失效信号与停用屏障合同：`activate` 中派生的自驱任务通过 `OwnershipToken` 感知归属失效，`wait_drained` 必须等待全部 `deactivate` 执行完毕才返回 `true`。

use kxed_core::plugin::AppState;
use kxed_runtime::resident::{
    DeactivateReason, OwnershipToken, Resident, ResidentCtx, ResidentId, ResidentService,
    ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::support::wait_until;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

type Error = String;

fn fresh_service() -> Arc<ResidentService> {
    Arc::new(ResidentService::new(ResidentSettings::default(), AppState::default()).unwrap())
}

static SOCKET_LOOP_STOPPED: AtomicBool = AtomicBool::new(false);
static SOCKET_LOST_BEFORE_DEACTIVATE: AtomicBool = AtomicBool::new(false);

/// 模拟账号长连接：`activate` 中派生仅持有 `OwnershipToken` 的读循环，靠归属失效信号主动断连。
struct Socket {
    token: OwnershipToken,
}

impl Resident for Socket {
    type Call = Unit;
    type Reply = Unit;
    type Error = Error;
    const NAME: &'static str = "kxed.resident.tests.ownership-socket";
    const KEY: u64 = 40_800;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(ctx: &ResidentCtx) -> Result<Self, Error> {
        let token = ctx.ownership();
        let watching = token.clone();
        tokio::spawn(async move {
            watching.lost().await;
            SOCKET_LOOP_STOPPED.store(true, Ordering::Release);
        });
        Ok(Socket { token })
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Error> {
        Ok(Unit)
    }

    async fn deactivate(&mut self, _reason: DeactivateReason, _ctx: &ResidentCtx) {
        SOCKET_LOST_BEFORE_DEACTIVATE.store(self.token.is_lost(), Ordering::Release);
    }
}

/// 归属先失效再执行 `deactivate`，使业务能在收尾开始前断开外部连接。
#[tokio::test]
async fn losing_ownership_wakes_the_self_driven_loop_before_deactivate_runs() {
    let service = fresh_service();
    let socket = service.resident::<Socket>(ResidentId::new("account-1").unwrap());
    socket.call(Unit).await.expect("cold activation succeeds");
    assert_eq!(service.active(), 1);
    assert!(
        !SOCKET_LOOP_STOPPED.load(Ordering::Acquire),
        "仍然持有归属时读循环不得停止"
    );

    service.drain();
    wait_until(
        || SOCKET_LOOP_STOPPED.load(Ordering::Acquire),
        "socket loop stopped",
    )
    .await;
    wait_until(|| service.active() == 0, "deactivation").await;
    assert!(
        SOCKET_LOST_BEFORE_DEACTIVATE.load(Ordering::Acquire),
        "deactivate 开始时归属必须已经失效"
    );
}

static SLOW_DEACTIVATED: AtomicBool = AtomicBool::new(false);

struct Slow;

impl Resident for Slow {
    type Call = Unit;
    type Reply = Unit;
    type Error = Error;
    const NAME: &'static str = "kxed.resident.tests.ownership-slow";
    const KEY: u64 = 40_801;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Error> {
        Ok(Slow)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Error> {
        Ok(Unit)
    }

    async fn deactivate(&mut self, _reason: DeactivateReason, _ctx: &ResidentCtx) {
        tokio::time::sleep(Duration::from_millis(150)).await;
        SLOW_DEACTIVATED.store(true, Ordering::Release);
    }
}

/// `drain()` 仅广播停用信号，由 `wait_drained` 等待全部实体完成 `deactivate`。
#[tokio::test]
async fn the_drain_barrier_reports_whether_every_entity_finished_deactivating() {
    let service = fresh_service();
    let slow = service.resident::<Slow>(ResidentId::new("account-2").unwrap());
    slow.call(Unit).await.expect("cold activation succeeds");
    assert_eq!(service.active(), 1);

    service.drain();
    assert!(
        !service.wait_drained(Duration::from_millis(20)).await,
        "预算耗尽必须如实返回 false，不得谎报已收尾"
    );
    assert!(!SLOW_DEACTIVATED.load(Ordering::Acquire));

    assert!(service.wait_drained(kxed_core::testing::EVENT_LIMIT).await);
    assert_eq!(service.active(), 0);
    assert!(
        SLOW_DEACTIVATED.load(Ordering::Acquire),
        "屏障返回 true 时 deactivate 必须已经跑完"
    );
}

struct Exploding;

impl Resident for Exploding {
    type Call = Unit;
    type Reply = Unit;
    type Error = Error;
    const NAME: &'static str = "kxed.resident.tests.ownership-exploding";
    const KEY: u64 = 40_802;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Error> {
        Ok(Exploding)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Error> {
        Ok(Unit)
    }

    async fn deactivate(&mut self, _reason: DeactivateReason, _ctx: &ResidentCtx) {
        panic!("resident deactivate intentionally panicked");
    }
}

/// `deactivate` panic 会单独计入 `deactivate_panic_total`，与正常停用区分。
#[tokio::test]
async fn a_panicking_deactivate_is_counted_separately_from_a_clean_stop() {
    let service = fresh_service();
    let exploding = service.resident::<Exploding>(ResidentId::new("account-3").unwrap());
    exploding
        .call(Unit)
        .await
        .expect("cold activation succeeds");

    service.drain();
    wait_until(|| service.active() == 0, "deactivation").await;
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.deactivate_panic_total, 1);
    assert_eq!(snapshot.deactivate_force_total, 0);
    assert_eq!(snapshot.deactivate_shutdown, 1);
}
