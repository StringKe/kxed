//! actor 退出路径的运行期合同：`activate` 与 `deactivate` 都可能永不返回，框架
//! 必须在有界预算内真的取消它们的 future 并 join，而不是发一个信号就宣布收口。
//! 判据是业务类型的 `Drop` 计数——只有 future 被析构它才会增加。

use kxed_core::plugin::PluginManager;
use kxed_fabric::{CountingHandler, FabricHandle};
use kxed_resident::{
    DeactivateReason, OwnershipToken, Resident, ResidentCtx, ResidentFuture, ResidentId,
    ResidentPlugin, ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::wait_until;

mod support;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

/// `deactivate_timeout` 取满量程：这几条用例要证明的是「框架强制取消」，不是
/// 「业务的收尾超时自己救了场」。
fn teardown_settings() -> ResidentSettings {
    ResidentSettings {
        call_timeout: Duration::from_secs(30),
        activate_timeout: Duration::from_secs(60),
        deactivate_timeout: Duration::from_secs(30),
        idle_timeout: Duration::ZERO,
        ..ResidentSettings::default()
    }
}

/// `activate` 永不返回。业务回调必须支持被取消，否则一个卡住的冷激活能把整个
/// 进程的退出拖满 `activate_timeout`，而那段时间新 owner 已经在服务同一实体。
struct WedgedActivate;

impl Resident for WedgedActivate {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.teardown-activate";
    const KIND: u16 = 41_600;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(std::future::pending())
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }
}

#[tokio::test]
async fn activate_is_interrupted_by_shutdown() {
    let service = Arc::new(
        ResidentService::new(teardown_settings(), kxed_core::plugin::AppState::default()).unwrap(),
    );
    let started = std::time::Instant::now();
    service
        .of::<WedgedActivate>(ResidentId::new("room-activating").unwrap())
        .notify(Unit)
        .await
        .expect("cold activation is admitted");
    assert_eq!(service.active(), 1);

    service.drain();
    wait_until(
        || service.active() == 0,
        Duration::from_secs(5),
        "卡住的 activate 没有被 shutdown 中断",
    )
    .await;
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "退出不得依赖 activate_timeout 到期"
    );
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.activate_interrupted, 1);
    assert_eq!(snapshot.activate_timeout, 0);
    assert_eq!(snapshot.activate_ok, 0);
}

static STUCK_DROPPED: AtomicUsize = AtomicUsize::new(0);
static STUCK_OWNERSHIP: Mutex<Option<OwnershipToken>> = Mutex::new(None);

/// `deactivate` 永不返回：`deactivate_timeout` 远大于测试预算，所以实体只可能
/// 被框架强制取消，不可能靠自己的超时退出。
struct Stuck;

impl Drop for Stuck {
    fn drop(&mut self) {
        STUCK_DROPPED.fetch_add(1, Ordering::SeqCst);
    }
}

impl Resident for Stuck {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.teardown-stuck";
    const KIND: u16 = 41_601;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async move {
            *STUCK_OWNERSHIP.lock().unwrap() = Some(ctx.ownership());
            Ok(Stuck)
        })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(std::future::pending())
    }
}

#[tokio::test]
async fn drain_aborts_and_joins_actors_when_budget_is_exhausted() {
    let service = Arc::new(
        ResidentService::new(teardown_settings(), kxed_core::plugin::AppState::default()).unwrap(),
    );
    service
        .of::<Stuck>(ResidentId::new("room-stuck").unwrap())
        .call(Unit)
        .await
        .expect("cold activation succeeds");
    let ownership = STUCK_OWNERSHIP.lock().unwrap().clone().expect("token");

    service.drain();
    assert!(
        !service.wait_drained(Duration::from_millis(50)).await,
        "自愿收尾永不完成，屏障必须如实返回 false"
    );
    assert_eq!(service.active(), 1);
    assert_eq!(
        STUCK_DROPPED.load(Ordering::SeqCst),
        0,
        "只发信号不取消时业务状态仍然活着"
    );

    service.abort_actors();
    assert!(
        service.join_actors(Duration::from_secs(5)).await,
        "abort 之后 join 必须真的完成"
    );
    assert_eq!(service.active(), 0);
    assert_eq!(
        STUCK_DROPPED.load(Ordering::SeqCst),
        1,
        "join 返回 true 时 actor future 必须已经析构"
    );
    assert!(ownership.is_lost());
}

static HUNG_STARTED: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Step {
    Hang,
    Quick,
}

/// 第一次激活里的 `Hang` 永不返回，把后面的调用压在邮箱里，直到 actor 被 abort。
struct Hung;

impl Resident for Hung {
    type Call = Step;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.teardown-hung";
    const KIND: u16 = 41_603;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Hung) })
    }

    fn handle<'a>(
        &'a mut self,
        step: Step,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async move {
            if step == Step::Hang {
                HUNG_STARTED.fetch_add(1, Ordering::SeqCst);
                std::future::pending::<()>().await;
            }
            Ok(Unit)
        })
    }
}

/// abort 不是 handler panic：执行中的调用可能已经执行，回 `Interrupted`；排在它后面、
/// handler 从没见过的调用原样交回，框架按 `Unavailable` 重试到新的激活上。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn abort_answers_the_running_call_interrupted_and_retries_the_queued_one() {
    let service = Arc::new(
        ResidentService::new(teardown_settings(), kxed_core::plugin::AppState::default()).unwrap(),
    );
    let id = ResidentId::new("room-hung").unwrap();
    let running = tokio::spawn({
        let resident = service.of::<Hung>(id.clone());
        async move { resident.call(Step::Hang).await }
    });
    wait_until(
        || HUNG_STARTED.load(Ordering::SeqCst) == 1,
        Duration::from_secs(5),
        "Hang 没有进入 handler",
    )
    .await;
    let queued = tokio::spawn({
        let resident = service.of::<Hung>(id);
        async move { resident.call(Step::Quick).await }
    });
    wait_until(
        || service.metrics_snapshot().mailbox_depth == 1,
        Duration::from_secs(5),
        "Quick 没有排进 mailbox",
    )
    .await;
    assert!(
        service
            .render_metrics()
            .contains("\nkxed_resident_mailbox_depth 1\n"),
        "gauge 与快照必须读同一个 mailbox 深度"
    );

    service.abort_actors();
    assert!(service.join_actors(Duration::from_secs(5)).await);

    assert_eq!(
        running.await.unwrap(),
        Err(kxed_resident::ResidentCallError::Interrupted)
    );
    assert_eq!(queued.await.unwrap(), Ok(Unit));
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.call_panic, 0);
    assert!(snapshot.call_retried_total >= 1);
}

static WEDGED_DROPPED: AtomicUsize = AtomicUsize::new(0);

struct Wedged;

impl Drop for Wedged {
    fn drop(&mut self) {
        WEDGED_DROPPED.fetch_add(1, Ordering::SeqCst);
    }
}

impl Resident for Wedged {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.teardown-wedged";
    const KIND: u16 = 41_602;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Wedged) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(std::future::pending())
    }
}

inventory::submit! {
    kxed_resident::ResidentDecl {
        kind: Wedged::KIND,
        namespace: Wedged::NAMESPACE,
        type_path: concat!(module_path!(), "::Wedged"),
        version: Wedged::VERSION,
        max_call_bytes: Wedged::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Wedged::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Wedged::IDLE_TIMEOUT,
        erased: kxed_resident::erased_resident::<Wedged>,
    }
}

/// `ResidentPlugin` 声明 `CleanupBarrier::Shutdown`：manager 不再用外层超时把
/// 这个 hook 的 future 丢掉，hook 自己在有界预算里 abort 加 join。因此
/// `manager.shutdown()` 返回时，卡住的实体状态必须已经析构而不是等进程退出。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_shutdown_returns_only_after_actor_futures_are_dropped() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    fabric.set_resident_hosting(true);
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::from_secs(3));
    manager.provide(fabric.clone()).unwrap();
    manager
        .register(ResidentPlugin::new(teardown_settings()))
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<ResidentService>().unwrap();
    service
        .of::<Wedged>(ResidentId::new("room-wedged").unwrap())
        .call(Unit)
        .await
        .expect("cold activation succeeds");
    assert_eq!(WEDGED_DROPPED.load(Ordering::SeqCst), 0);

    manager.begin_shutdown();
    // 排空失败会汇总成 cleanup error；这条用例断言的是取消与析构，不是成功排空。
    let _ = manager.shutdown().await;
    assert_eq!(
        WEDGED_DROPPED.load(Ordering::SeqCst),
        1,
        "shutdown 返回时卡住的 actor future 必须已经析构"
    );
    assert_eq!(service.active(), 0);
    fabric.shutdown().await;
}
