//! tick 没有执行时限，执行期间同一实体的邮箱与空闲回收都在等它；这段阻塞必须能从
//! `kxed_resident_tick_inflight` 与 `kxed_resident_tick_seconds_total` 上看到。

use super::*;
use crate::error::ResidentCallError;
use tokio::sync::Notify;

#[derive(Default)]
struct TickProbe {
    ticks: AtomicUsize,
    started: Notify,
    release: Notify,
}

/// 只有第一次 tick 停在 release 上，之后的 tick 立即返回。
struct SlowTick(Arc<TickProbe>);

impl Resident for SlowTick {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.tick-slow";
    const KIND: u16 = 40_820;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;
    const TICK_INTERVAL: Duration = Duration::from_millis(10);

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async move { Ok(Self(ctx.state::<TickProbe>().unwrap())) })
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
            if self.0.ticks.fetch_add(1, Ordering::SeqCst) == 0 {
                self.0.started.notify_one();
                self.0.release.notified().await;
            }
            Ok(())
        })
    }
}

#[tokio::test(start_paused = true)]
async fn a_blocking_tick_is_reported_in_flight_and_its_duration_accumulates() {
    let state = AppState::with_framework_state(TickProbe::default()).unwrap();
    let probe = state.get::<TickProbe>().unwrap();
    let service = Arc::new(ResidentService::new(settings(), state).unwrap());
    let room = service.of::<SlowTick>(ResidentId::new("room-1").unwrap());
    assert_eq!(room.call(Unit).await, Ok(Unit));
    probe.started.notified().await;

    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.tick_inflight, 1);
    assert_eq!(snapshot.tick_total, 0);
    let rendered = service.render_metrics();
    assert!(rendered.contains("kxed_resident_tick_inflight 1\n"));
    // tick 执行期间调用在邮箱里等，调用方的截止时间先到。
    let blocked = room.call_until(Unit, Duration::from_millis(500)).await;
    assert_eq!(blocked, Err(ResidentCallError::Timeout));
    tokio::time::sleep(Duration::from_secs(2)).await;

    probe.release.notify_one();
    wait_until(
        || service.metrics_snapshot().call_abandoned_total == 1,
        "tick 结束后出队的已放弃调用没有被跳过",
    )
    .await;
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.tick_inflight, 0);
    assert!(snapshot.tick_total >= 1, "{snapshot:?}");
    assert!(
        snapshot.tick_nanos_total >= Duration::from_secs(2).as_nanos() as u64,
        "{snapshot:?}"
    );
    assert_eq!(snapshot.handle_call_ok, 1);
}
