//! 排队期间调用方已经放弃的 Call 出队时不交给 handler，只计 `kxed_resident_call_abandoned_total`；
//! 远端 owner 的入站等待以帧里携带的调用方剩余预算为界。

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use tokio::sync::Notify;

#[derive(Default)]
struct Probe {
    handled: AtomicUsize,
    entered: Notify,
    gate: Notify,
}

/// 第一次调用停在 gate 上，把后续调用压在邮箱里。
struct FirstBlocks(Arc<Probe>);

impl Resident for FirstBlocks {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.inbound-first-blocks";
    const KIND: u16 = 40_506;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async move { Ok(Self(ctx.state::<Probe>().unwrap())) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async move {
            if self.0.handled.fetch_add(1, SeqCst) == 0 {
                self.0.entered.notify_one();
                self.0.gate.notified().await;
            }
            Ok(Unit)
        })
    }
}

fn probed_state() -> (AppState, Arc<Probe>) {
    let state = AppState::with_framework_state(Probe::default()).unwrap();
    let probe = state.get::<Probe>().unwrap();
    (state, probe)
}

fn room() -> ResidentId {
    ResidentId::new("room-abandoned").unwrap()
}

fn remote_call(
    service: &Arc<ResidentService>,
    budget: Duration,
) -> impl std::future::Future<Output = ResidentCallReply> {
    let service = service.clone();
    let call = crate::wire::encode_bounded(&Unit, FirstBlocks::MAX_ENCODED_CALL_BYTES).unwrap();
    let limit = FirstBlocks::MAX_ENCODED_REPLY_BYTES as u32;
    async move { accept_call::<FirstBlocks>(&service, room(), call, limit, budget).await }
}

#[tokio::test(start_paused = true)]
async fn a_remote_call_whose_caller_budget_ran_out_in_the_queue_never_runs() {
    let (state, probe) = probed_state();
    let local = NodeId(1);
    let settings = release_settings(Duration::from_millis(100));
    let (service, placement) = ResidentService::for_clustered_test(settings, state, local);
    let service = Arc::new(service);
    placement.publish_single(local, local);
    let first = tokio::spawn(remote_call(&service, PATIENT));
    probe.entered.notified().await;

    let started = tokio::time::Instant::now();
    let reply = remote_call(&service, Duration::from_millis(200)).await;
    assert_eq!(reply, ResidentCallReply::Timeout);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "owner 没有按调用方预算结束等待: {:?}",
        started.elapsed()
    );

    probe.gate.notify_one();
    assert!(matches!(first.await.unwrap(), ResidentCallReply::Ok(_)));
    assert!(matches!(
        remote_call(&service, PATIENT).await,
        ResidentCallReply::Ok(_)
    ));
    assert_eq!(probe.handled.load(SeqCst), 2, "已放弃的调用被执行了");
    assert_eq!(service.metrics_snapshot().call_abandoned_total, 1);
}

/// 发送时预算已耗尽（`budget_ms` 截断成 0）的帧在选路前回 `Timeout`，不冷激活一个没人等应答的实例。
#[tokio::test(start_paused = true)]
async fn a_remote_call_with_no_budget_left_never_cold_activates() {
    let (state, probe) = probed_state();
    let local = NodeId(1);
    let settings = release_settings(Duration::from_millis(100));
    let (service, placement) = ResidentService::for_clustered_test(settings, state, local);
    let service = Arc::new(service);
    placement.publish_single(local, local);

    let reply = remote_call(&service, Duration::ZERO).await;
    assert_eq!(reply, ResidentCallReply::Timeout);
    assert_eq!(service.active(), 0);
    assert_eq!(probe.handled.load(SeqCst), 0);
    assert_eq!(service.metrics_snapshot().activate_ok, 0);

    probe.handled.store(1, SeqCst);
    let reply = remote_call(&service, PATIENT).await;
    assert!(matches!(reply, ResidentCallReply::Ok(_)), "{reply:?}");
    assert_eq!(service.metrics_snapshot().activate_ok, 1);
}

#[tokio::test(start_paused = true)]
async fn a_local_call_that_timed_out_in_the_queue_never_runs() {
    let (state, probe) = probed_state();
    let settings = release_settings(Duration::from_millis(100));
    let service = Arc::new(ResidentService::new(settings, state).unwrap());
    let blocking = service.of::<FirstBlocks>(room());
    let first = tokio::spawn(async move { blocking.call(Unit).await });
    probe.entered.notified().await;

    let queued = service
        .of::<FirstBlocks>(room())
        .call_until(Unit, Duration::from_millis(200))
        .await;
    assert_eq!(queued, Err(ResidentCallError::Timeout));

    probe.gate.notify_one();
    assert_eq!(first.await.unwrap(), Ok(Unit));
    assert_eq!(service.of::<FirstBlocks>(room()).call(Unit).await, Ok(Unit));
    assert_eq!(probe.handled.load(SeqCst), 2, "已放弃的调用被执行了");
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.call_abandoned_total, 1);
    assert_eq!(snapshot.handle_call_ok, 2);
}
