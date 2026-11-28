use kxed_core::plugin::AppState;
use kxed_runtime::resident::{
    Resident, ResidentCtx, ResidentId, ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

struct ControlledTick<const MODE: u8>;

impl<const MODE: u8> Resident for ControlledTick<MODE> {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.tick-control";
    const KEY: u64 = 41_600 + MODE as u64;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = if MODE == 2 {
        Duration::from_millis(20)
    } else {
        Duration::ZERO
    };
    const TICK_INTERVAL: Duration = Duration::from_millis(5);

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Self)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
    }

    async fn tick(&mut self, ctx: &ResidentCtx) -> Result<(), Unit> {
        match MODE {
            0 => ctx.stop(),
            1 => ctx.supersede(),
            _ => tokio::time::sleep(Duration::from_millis(50)).await,
        }
        Ok(())
    }
}

async fn activate<const MODE: u8>() -> Arc<ResidentService> {
    let service =
        Arc::new(ResidentService::new(ResidentSettings::default(), AppState::default()).unwrap());
    assert_eq!(
        service
            .resident::<ControlledTick<MODE>>(ResidentId::new("entity").unwrap())
            .call(Unit)
            .await,
        Ok(Unit)
    );
    service
}

#[tokio::test(start_paused = true)]
async fn a_tick_can_stop_its_own_resident_without_another_call() {
    let service = activate::<0>().await;
    assert!(service.wait_drained(kxed_core::testing::EVENT_LIMIT).await);
    let metrics = service.metrics_snapshot();
    assert_eq!(metrics.deactivate_stopped, 1);
    assert_eq!(metrics.tick_total, 1);
}

#[tokio::test(start_paused = true)]
async fn a_tick_can_report_supersession_without_another_call() {
    let service = activate::<1>().await;
    assert!(service.wait_drained(kxed_core::testing::EVENT_LIMIT).await);
    let metrics = service.metrics_snapshot();
    assert_eq!(metrics.deactivate_superseded, 1);
    assert_eq!(metrics.tick_total, 1);
}

#[tokio::test(start_paused = true)]
async fn overdue_ticks_do_not_starve_an_expired_idle_deadline() {
    let service = activate::<2>().await;
    assert!(service.wait_drained(kxed_core::testing::EVENT_LIMIT).await);
    let metrics = service.metrics_snapshot();
    assert_eq!(metrics.deactivate_idle, 1);
    assert_eq!(metrics.tick_total, 1);
}
