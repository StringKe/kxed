//! 归属失效信号与停用屏障的运行期合同：业务在 `activate` 里 spawn 的自驱任务
//! 拿不到 `deactivate`，只能靠 `OwnershipToken` 知道自己已经不是 owner；drain
//! 必须等到 `deactivate` 真的跑完才返回，否则收尾会随进程退出被丢弃。

use kxed_core::plugin::AppState;
use kxed_resident::{
    DeactivateReason, OwnershipToken, Resident, ResidentCtx, ResidentFuture, ResidentId,
    ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

type Error = String;

fn fresh_service() -> Arc<ResidentService> {
    Arc::new(ResidentService::new(
        ResidentSettings::default(),
        AppState::default(),
    ))
}

async fn wait_until(mut predicate: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !predicate() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("resident behavior reached its deadline");
}

static SOCKET_LOOP_STOPPED: AtomicBool = AtomicBool::new(false);
static SOCKET_LOST_BEFORE_DEACTIVATE: AtomicBool = AtomicBool::new(false);

/// 模拟账号长连接：`activate` 里 spawn 一条读循环，它只持有 `OwnershipToken`，
/// 框架没有它的句柄，断连必须由这个信号触发。
struct Socket {
    token: OwnershipToken,
}

impl Resident for Socket {
    type Call = Unit;
    type Reply = Unit;
    type Error = Error;
    const NAMESPACE: &'static str = "kxed.resident.tests.ownership-socket";
    const KIND: u16 = 40_800;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Error>> {
        Box::pin(async move {
            let token = ctx.ownership();
            let watching = token.clone();
            tokio::spawn(async move {
                watching.lost().await;
                SOCKET_LOOP_STOPPED.store(true, Ordering::Release);
            });
            Ok(Socket { token })
        })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Error>> {
        Box::pin(async move { Ok(Unit) })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async move {
            SOCKET_LOST_BEFORE_DEACTIVATE.store(self.token.is_lost(), Ordering::Release);
        })
    }
}

/// 归属先失效再收尾：业务因此有机会在 `deactivate` 之前就把外部连接断掉，而不
/// 是在框架已经开始收尾之后才知道自己已经不是 owner。
#[tokio::test]
async fn losing_ownership_wakes_the_self_driven_loop_before_deactivate_runs() {
    let service = fresh_service();
    let socket = service.of::<Socket>(ResidentId::new("account-1").unwrap());
    socket.call(Unit).await.expect("cold activation succeeds");
    assert_eq!(service.active(), 1);
    assert!(
        !SOCKET_LOOP_STOPPED.load(Ordering::Acquire),
        "仍然持有归属时读循环不得停止"
    );

    service.drain();
    wait_until(|| SOCKET_LOOP_STOPPED.load(Ordering::Acquire)).await;
    wait_until(|| service.active() == 0).await;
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
    const NAMESPACE: &'static str = "kxed.resident.tests.ownership-slow";
    const KIND: u16 = 40_801;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Error>> {
        Box::pin(async { Ok(Slow) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Error>> {
        Box::pin(async move { Ok(Unit) })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            SLOW_DEACTIVATED.store(true, Ordering::Release);
        })
    }
}

/// `drain()` 只广播信号，屏障是 `wait_drained`：预算不够时如实返回 false，够时
/// 返回 true 且此刻全部实体已经收尾完毕。
#[tokio::test]
async fn the_drain_barrier_reports_whether_every_entity_finished_deactivating() {
    let service = fresh_service();
    let slow = service.of::<Slow>(ResidentId::new("account-2").unwrap());
    slow.call(Unit).await.expect("cold activation succeeds");
    assert_eq!(service.active(), 1);

    service.drain();
    assert!(
        !service.wait_drained(Duration::from_millis(20)).await,
        "预算耗尽必须如实返回 false，不得谎报已收尾"
    );
    assert!(!SLOW_DEACTIVATED.load(Ordering::Acquire));

    assert!(service.wait_drained(Duration::from_secs(5)).await);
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
    const NAMESPACE: &'static str = "kxed.resident.tests.ownership-exploding";
    const KIND: u16 = 40_802;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Error>> {
        Box::pin(async { Ok(Exploding) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Error>> {
        Box::pin(async move { Ok(Unit) })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async {
            panic!("resident deactivate intentionally panicked");
        })
    }
}

/// 收尾 panic 时状态没有落盘，而调用方早就拿到了结果：没有专属计数，指标上它
/// 与一次成功停用完全一样。
#[tokio::test]
async fn a_panicking_deactivate_is_counted_separately_from_a_clean_stop() {
    let service = fresh_service();
    let exploding = service.of::<Exploding>(ResidentId::new("account-3").unwrap());
    exploding
        .call(Unit)
        .await
        .expect("cold activation succeeds");

    service.drain();
    wait_until(|| service.active() == 0).await;
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.deactivate_panic, 1);
    assert_eq!(snapshot.deactivate_forced, 0);
    assert_eq!(snapshot.deactivate_shutdown, 1);
}
