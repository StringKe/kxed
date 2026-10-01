//! activate、handle 与 deactivate 慢但成功时不出现在任何结局计数里，只能从
//! `*_inflight` 与 `*_seconds_total` 上看到；owner 侧日志按命名空间与事件类别限频。

use super::*;
use crate::error::ResidentCallError;
use crate::metrics::OwnerLog;
use crate::DeactivateReason;
use tokio::sync::Notify;

#[derive(Default)]
struct Gates {
    entered: Notify,
    release: Notify,
}

impl Gates {
    async fn pass(&self) {
        self.entered.notify_one();
        self.release.notified().await;
    }
}

/// 三个回调都先报告进入，再停在 release 上等测试放行。
struct Gated(Arc<Gates>);

impl Resident for Gated {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.callback-gated";
    const KIND: u16 = 40_821;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async move {
            let gates = ctx.state::<Gates>().unwrap();
            gates.pass().await;
            Ok(Self(gates))
        })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async move {
            self.0.pass().await;
            Ok(Unit)
        })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async move { self.0.pass().await })
    }
}

fn at_least(nanos: u64, millis: u64) -> bool {
    nanos >= Duration::from_millis(millis).as_nanos() as u64
}

#[tokio::test(start_paused = true)]
async fn slow_callbacks_are_reported_in_flight_and_their_durations_accumulate() {
    let state = AppState::with_framework_state(Gates::default()).unwrap();
    let gates = state.get::<Gates>().unwrap();
    let service = Arc::new(ResidentService::new(settings(), state).unwrap());
    let id = ResidentId::new("room-1").unwrap();
    let room = service.of::<Gated>(id.clone());
    let call = tokio::spawn(async move { room.call(Unit).await });

    gates.entered.notified().await;
    assert_eq!(service.metrics_snapshot().activate_inflight, 1);
    assert!(service
        .render_metrics()
        .contains("kxed_resident_activate_inflight 1\n"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    gates.release.notify_one();

    gates.entered.notified().await;
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.activate_inflight, 0, "{snapshot:?}");
    assert!(at_least(snapshot.activate_nanos_total, 300), "{snapshot:?}");
    assert_eq!(snapshot.handle_call_inflight, 1, "{snapshot:?}");
    let rendered = service.render_metrics();
    assert!(rendered.contains("kxed_resident_handle_inflight{source=\"call\"} 1\n"));
    assert!(rendered.contains("kxed_resident_handle_inflight{source=\"notify\"} 0\n"));
    assert!(rendered.contains("# TYPE kxed_resident_handle_seconds_total counter\n"));
    tokio::time::sleep(Duration::from_millis(400)).await;
    gates.release.notify_one();
    assert_eq!(call.await.unwrap(), Ok(Unit));

    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.handle_call_inflight, 0, "{snapshot:?}");
    assert!(
        at_least(snapshot.handle_call_nanos_total, 400),
        "{snapshot:?}"
    );
    assert_eq!(snapshot.handle_notify_nanos_total, 0, "{snapshot:?}");

    assert_eq!(service.of::<Gated>(id).stop().await, Ok(true));
    gates.entered.notified().await;
    assert_eq!(service.metrics_snapshot().deactivate_inflight, 1);
    assert!(service
        .render_metrics()
        .contains("kxed_resident_deactivate_inflight 1\n"));
    tokio::time::sleep(Duration::from_millis(200)).await;
    gates.release.notify_one();
    wait_until(
        || service.metrics_snapshot().deactivate_inflight == 0,
        "deactivate 返回后在途数没有归零",
    )
    .await;
    let snapshot = service.metrics_snapshot();
    assert!(
        at_least(snapshot.deactivate_nanos_total, 200),
        "{snapshot:?}"
    );
    assert_eq!(snapshot.deactivate_forced, 0, "{snapshot:?}");
    assert!(service
        .render_metrics()
        .contains("# TYPE kxed_resident_deactivate_seconds_total counter\n"));
}

struct Panicking;

impl Resident for Panicking {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.callback-panicking";
    const KIND: u16 = 40_822;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Panicking) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { panic!("handler bug") })
    }
}

/// 故障实体每次调用都 panic：同一窗口内只放行第一条日志，其余计入下一条的 `suppressed`。
#[tokio::test(start_paused = true)]
async fn repeated_handler_panics_share_one_log_window() {
    let service = service();
    let room = service.of::<Panicking>(ResidentId::new("room-1").unwrap());
    for _ in 0..3 {
        assert_eq!(room.call(Unit).await, Err(ResidentCallError::Panic));
    }
    assert_eq!(service.metrics_snapshot().handle_call_panic, 3);

    let metrics = service.metrics();
    let namespace = Panicking::NAMESPACE;
    assert_eq!(
        metrics.admit_owner_log(namespace, OwnerLog::CallPanic),
        None
    );
    assert_eq!(
        metrics.admit_owner_log(namespace, OwnerLog::CallTimeout),
        Some(0)
    );
    assert_eq!(
        metrics.admit_owner_log(namespace, OwnerLog::NotifyPanic),
        Some(0)
    );
    tokio::time::advance(Duration::from_secs(10)).await;
    assert_eq!(
        metrics.admit_owner_log(namespace, OwnerLog::CallPanic),
        Some(3)
    );
}
