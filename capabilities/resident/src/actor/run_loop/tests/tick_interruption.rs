use super::*;
use crate::DeactivateReason;
use std::sync::atomic::AtomicBool;
use tokio::sync::Notify;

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

/// 没有 watch loop 发让出信号：租约按时钟到期本身就要打断正在执行的 tick。
#[tokio::test(start_paused = true)]
async fn lease_expiry_by_clock_cancels_a_pending_tick_before_deactivation() {
    let state = AppState::with_framework_state(TickState::default()).unwrap();
    let observed = state.get::<TickState>().unwrap();
    let local = NodeId(1);
    let (service, placement) = ResidentService::for_clustered_test(settings(), state, local);
    let service = Arc::new(service);
    placement.publish_single(local, local);
    placement.refresh_lease(tokio::time::Instant::now(), Duration::from_secs(1));
    let id = ResidentId::new("waiting").unwrap();
    assert_eq!(service.of::<WaitingTick>(id).call(Unit).await, Ok(Unit));
    tokio::time::timeout(Duration::from_millis(500), observed.started.notified())
        .await
        .unwrap();

    wait_until(|| service.active() == 0, "租约到期没有打断 tick").await;
    assert!(observed.deactivated.load(Ordering::Acquire));
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.deactivate_relocated, 1);
    assert_eq!(snapshot.tick_total, 0);
}
