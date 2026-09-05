use kxed_core::plugin::AppState;
use kxed_resident::{
    Resident, ResidentCtx, ResidentFuture, ResidentId, ResidentService, ResidentSettings,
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
    const NAMESPACE: &'static str = "kxed.resident.tests.tick-control";
    const KIND: u16 = 41_600 + MODE as u16;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = if MODE == 2 {
        Duration::from_millis(20)
    } else {
        Duration::ZERO
    };
    const TICK_INTERVAL: Duration = Duration::from_millis(5);

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Self) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }

    fn tick<'a>(&'a mut self, ctx: &'a ResidentCtx) -> ResidentFuture<'a, Result<(), Unit>> {
        Box::pin(async move {
            match MODE {
                0 => ctx.stop(),
                1 => ctx.supersede(),
                _ => tokio::time::sleep(Duration::from_millis(50)).await,
            }
            Ok(())
        })
    }
}

async fn activate<const MODE: u8>() -> Arc<ResidentService> {
    let service = Arc::new(ResidentService::new(
        ResidentSettings::default(),
        AppState::default(),
    ));
    assert_eq!(
        service
            .of::<ControlledTick<MODE>>(ResidentId::new("entity").unwrap())
            .call(Unit)
            .await,
        Ok(Unit)
    );
    service
}

#[tokio::test(start_paused = true)]
async fn a_tick_can_stop_its_own_resident_without_another_call() {
    let service = activate::<0>().await;
    assert!(service.wait_drained(Duration::from_secs(1)).await);
    let metrics = service.metrics_snapshot();
    assert_eq!(metrics.deactivate_stopped, 1);
    assert_eq!(metrics.tick_total, 1);
}

#[tokio::test(start_paused = true)]
async fn a_tick_can_report_supersession_without_another_call() {
    let service = activate::<1>().await;
    assert!(service.wait_drained(Duration::from_secs(1)).await);
    let metrics = service.metrics_snapshot();
    assert_eq!(metrics.deactivate_superseded, 1);
    assert_eq!(metrics.tick_total, 1);
}

#[tokio::test(start_paused = true)]
async fn overdue_ticks_do_not_starve_an_expired_idle_deadline() {
    let service = activate::<2>().await;
    assert!(service.wait_drained(Duration::from_secs(1)).await);
    let metrics = service.metrics_snapshot();
    assert_eq!(metrics.deactivate_idle, 1);
    assert_eq!(metrics.tick_total, 1);
}
