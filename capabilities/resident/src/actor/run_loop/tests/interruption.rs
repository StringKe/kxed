use super::*;
use crate::actor::{CallReply, Envelope, PendingCall};
use crate::error::ResidentCallError;
use crate::DeactivateReason;
use std::sync::atomic::AtomicBool;
use tokio::sync::{oneshot, Notify};

#[derive(Default)]
struct TickState {
    started: Notify,
    dropped: AtomicBool,
    deactivated: AtomicBool,
}

struct TickGuard(Arc<TickState>);

impl Drop for TickGuard {
    fn drop(&mut self) {
        self.0.dropped.store(true, Ordering::Release);
    }
}

struct WaitingTick(Arc<TickState>);

impl Resident for WaitingTick {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.waiting-tick";
    const KIND: u16 = 40_816;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;
    const TICK_INTERVAL: Duration = Duration::from_millis(10);

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async move { Ok(Self(ctx.state::<TickState>().unwrap())) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }

    fn tick<'a>(&'a mut self, _ctx: &'a ResidentCtx) -> ResidentFuture<'a, Result<(), Unit>> {
        Box::pin(async move {
            let _guard = TickGuard(self.0.clone());
            self.0.started.notify_one();
            std::future::pending().await
        })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async move {
            assert!(self.0.dropped.load(Ordering::Acquire));
            self.0.deactivated.store(true, Ordering::Release);
        })
    }
}

#[tokio::test]
async fn shutdown_cancels_a_pending_tick_before_deactivation() {
    let state = AppState::with_framework_state(TickState::default()).unwrap();
    let observed = state.get::<TickState>().unwrap();
    let service = Arc::new(ResidentService::new(settings(), state).unwrap());
    let resident = service.of::<WaitingTick>(ResidentId::new("waiting").unwrap());
    assert_eq!(resident.call(Unit).await, Ok(Unit));
    tokio::time::timeout(Duration::from_secs(2), observed.started.notified())
        .await
        .unwrap();

    service.drain();
    assert!(service.wait_drained(Duration::from_secs(2)).await);
    assert!(observed.deactivated.load(Ordering::Acquire));
    assert_eq!(service.metrics_snapshot().deactivate_shutdown, 1);
}

#[tokio::test]
async fn relocation_cancels_a_pending_tick_before_deactivation() {
    let state = AppState::with_framework_state(TickState::default()).unwrap();
    let observed = state.get::<TickState>().unwrap();
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(settings(), state, local);
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("waiting").unwrap();
    assert_eq!(
        service.of::<WaitingTick>(id.clone()).call(Unit).await,
        Ok(Unit)
    );
    tokio::time::timeout(Duration::from_secs(2), observed.started.notified())
        .await
        .unwrap();

    placement.publish_single(local, NodeId(2));
    assert!(matches!(
        service.route::<WaitingTick>(&id, 0),
        Ok(RouteTarget::Foreign(_))
    ));
    assert!(service.wait_drained(Duration::from_secs(2)).await);
    assert!(observed.deactivated.load(Ordering::Acquire));
    assert_eq!(service.metrics_snapshot().deactivate_relocated, 1);
}

#[derive(Default)]
struct ActivatingState {
    started: AtomicBool,
    dropped: AtomicBool,
    deactivated: AtomicBool,
    handled: AtomicUsize,
}

struct ActivatingGuard(Arc<ActivatingState>);

impl Drop for ActivatingGuard {
    fn drop(&mut self) {
        self.0.dropped.store(true, Ordering::Release);
    }
}

/// `activate` 永不自行返回，只能被让出信号取消。
struct StuckActivate(Arc<ActivatingState>);

impl Resident for StuckActivate {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.stuck-activate";
    const KIND: u16 = 40_819;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async move {
            let state = ctx.state::<ActivatingState>().unwrap();
            let _guard = ActivatingGuard(state.clone());
            state.started.store(true, Ordering::Release);
            std::future::pending::<()>().await;
            Ok(Self(state))
        })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        self.0.handled.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(Unit) })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        self.0.deactivated.store(true, Ordering::Release);
        Box::pin(async {})
    }
}

/// 本机失去归属时正在执行的 `activate` 被丢弃且不调用 `deactivate`；排队的 Call 从未进过 handler，
/// 原样交回为 `Unavailable`，调用方据此按新视图重试。
#[tokio::test]
async fn relocation_interrupts_activate_and_hands_queued_calls_back_unavailable() {
    let state = AppState::with_framework_state(ActivatingState::default()).unwrap();
    let observed = state.get::<ActivatingState>().unwrap();
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(settings(), state, local);
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("activating").unwrap();
    let Ok(RouteTarget::Local(handle, _budget)) = service.route::<StuckActivate>(&id, 0) else {
        panic!("本机必须是这个 key 的 owner");
    };
    let mut replies = Vec::new();
    for _ in 0..2 {
        let (reply, answered) = oneshot::channel();
        let call = Envelope::<StuckActivate>::Call(PendingCall::new(Unit, reply));
        handle
            .inbox
            .send(Box::new(call))
            .await
            .expect("邮箱接收投递");
        replies.push(answered);
    }
    wait_until(
        || observed.started.load(Ordering::Acquire),
        "activate 没有开始执行",
    )
    .await;

    placement.publish_single(local, NodeId(2));
    assert!(matches!(
        service.route::<StuckActivate>(&id, 0),
        Ok(RouteTarget::Foreign(_))
    ));
    for answered in replies {
        assert!(matches!(
            answered.await.expect("actor 必须给出结论"),
            CallReply::Returned(ResidentCallError::Unavailable, Unit)
        ));
    }
    wait_until(|| service.active() == 0, "中断的激活没有移除 slot").await;
    assert!(observed.dropped.load(Ordering::Acquire));
    assert!(!observed.deactivated.load(Ordering::Acquire));
    assert_eq!(observed.handled.load(Ordering::SeqCst), 0);
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.activate_interrupted, 1);
    assert_eq!(snapshot.activate_timeout, 0);
    assert_eq!(snapshot.deactivate_relocated, 0);
}

static LAPSED_ACTIVATIONS: AtomicUsize = AtomicUsize::new(0);

struct Lapsed;

impl Resident for Lapsed {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.lapsed-activate";
    const KIND: u16 = 40_823;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        LAPSED_ACTIVATIONS.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(Lapsed) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }
}

/// 冻结恢复的进程收不到让出信号：slot 提交之后、actor 第一次运行之前租约到期，
/// `activate` 不得执行，排队的 Call 交回 `Unavailable`。
#[tokio::test]
async fn a_lease_that_lapses_before_the_actor_runs_skips_activate() {
    let local = NodeId(1);
    let (service, placement) =
        ResidentService::for_clustered_test(settings(), AppState::default(), local);
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let id = ResidentId::new("lapsed").unwrap();
    let Ok(RouteTarget::Local(handle, _budget)) = service.route::<Lapsed>(&id, 0) else {
        panic!("本机必须是这个 key 的 owner");
    };
    placement.expire_lease();
    let (reply, answered) = oneshot::channel();
    handle
        .inbox
        .send(Box::new(Envelope::<Lapsed>::Call(PendingCall::new(
            Unit, reply,
        ))))
        .await
        .expect("邮箱接收投递");

    assert!(matches!(
        answered.await.expect("actor 必须给出结论"),
        CallReply::Returned(ResidentCallError::Unavailable, Unit)
    ));
    wait_until(|| service.active() == 0, "租约失效的激活没有移除 slot").await;
    assert_eq!(LAPSED_ACTIVATIONS.load(Ordering::SeqCst), 0);
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.activate_interrupted, 1);
    assert_eq!(snapshot.activate_ok, 0);
}

#[derive(Default)]
struct DetachedState {
    ctx: Mutex<Option<ResidentCtx>>,
    activations: AtomicUsize,
}

/// `activate` 把 ctx 交给 actor 之外的持有者，模拟业务 spawn 的后台任务。
struct Detached;

impl Resident for Detached {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.detached-ctx";
    const KIND: u16 = 40_817;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async move {
            let state = ctx.state::<DetachedState>().unwrap();
            state.activations.fetch_add(1, Ordering::SeqCst);
            *state.ctx.lock().unwrap() = Some(ctx);
            Ok(Detached)
        })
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
async fn supersede_or_stop_from_outside_the_actor_ends_an_idle_activation() {
    let state = AppState::with_framework_state(DetachedState::default()).unwrap();
    let observed = state.get::<DetachedState>().unwrap();
    let service = Arc::new(ResidentService::new(settings(), state).unwrap());
    let resident = service.of::<Detached>(ResidentId::new("detached").unwrap());
    assert_eq!(resident.call(Unit).await, Ok(Unit));

    let detached = || observed.ctx.lock().unwrap().take().unwrap();
    detached().supersede();
    wait_until(
        || service.metrics_snapshot().deactivate_superseded == 1,
        "actor 外的 supersede 没有结束本次激活",
    )
    .await;
    assert_eq!(resident.call(Unit).await, Ok(Unit));
    assert_eq!(observed.activations.load(Ordering::SeqCst), 2);

    detached().stop();
    wait_until(
        || service.metrics_snapshot().deactivate_stopped == 1,
        "actor 外的 stop 没有结束本次激活",
    )
    .await;
    assert_eq!(resident.call(Unit).await, Ok(Unit));
    assert_eq!(observed.activations.load(Ordering::SeqCst), 3);
}
