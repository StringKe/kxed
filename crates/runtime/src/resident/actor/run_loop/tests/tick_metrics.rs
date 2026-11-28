//! `tick` 无执行时限且阻塞同实体邮箱与空闲回收，在途计数与累计耗时通过 `kxed_resident_tick_in_flight` 与 `kxed_resident_tick_seconds_total` 暴露。

use super::*;
use crate::resident::error::ResidentCallError;
use kxed_core::AppCtxAccess as _;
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
    const NAME: &'static str = "kxed.resident.tests.tick-slow";
    const KEY: u64 = 40_820;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;
    const TICK_INTERVAL: Duration = Duration::from_millis(10);

    async fn activate(ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Self(ctx.state::<TickProbe>().unwrap()))
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
    }

    async fn tick(&mut self, _ctx: &ResidentCtx) -> Result<(), Unit> {
        if self.0.ticks.fetch_add(1, Ordering::SeqCst) == 0 {
            self.0.started.notify_one();
            self.0.release.notified().await;
        }
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn a_blocking_tick_is_reported_in_flight_and_its_duration_accumulates() {
    let state = AppState::with_framework_state(TickProbe::default()).unwrap();
    let probe = state.get::<TickProbe>().unwrap();
    let service = Arc::new(ResidentService::new(settings(), state).unwrap());
    let room = service.resident::<SlowTick>(ResidentId::new("room-1").unwrap());
    assert_eq!(room.call(Unit).await, Ok(Unit));
    probe.started.notified().await;

    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.tick_in_flight, 1);
    assert_eq!(snapshot.tick_total, 0);
    let rendered = service.render_metrics();
    assert!(rendered.contains("kxed_resident_tick_in_flight 1\n"));
    // tick 执行期间调用在邮箱里等，调用方的截止时间先到。
    let blocked = room.call_until(Unit, Duration::from_millis(500)).await;
    assert_eq!(blocked, Err(ResidentCallError::Timeout));
    tokio::time::sleep(Duration::from_secs(2)).await;

    probe.release.notify_one();
    wait_until(
        || service.metrics_snapshot().call_abandon_total == 1,
        "tick 结束后出队的已放弃调用没有被跳过",
    )
    .await;
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.tick_in_flight, 0);
    assert!(snapshot.tick_total >= 1, "{snapshot:?}");
    assert!(
        snapshot.tick_nanos_total >= Duration::from_secs(2).as_nanos() as u64,
        "{snapshot:?}"
    );
    assert_eq!(snapshot.handle_call_ok, 1);
}
