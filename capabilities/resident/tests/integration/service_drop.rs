use kxed_core::plugin::AppState;
use kxed_resident::{
    DeactivateReason, OwnershipToken, Resident, ResidentCtx, ResidentFuture, ResidentId,
    ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Default)]
struct Observed {
    ownership: Mutex<Option<OwnershipToken>>,
    deactivated: AtomicBool,
    changed: Notify,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Unit;

struct Hosted(Arc<Observed>);

impl Resident for Hosted {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "test.resident.service-drop";
    const KIND: u16 = 45_204;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async move {
            let observed = ctx.state::<Observed>().unwrap();
            *observed.ownership.lock().unwrap() = Some(ctx.ownership());
            Ok(Self(observed))
        })
    }

    fn handle<'a>(
        &'a mut self,
        _: Unit,
        _: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }

    fn deactivate<'a>(&'a mut self, reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async move {
            assert_eq!(reason, DeactivateReason::Shutdown);
            self.0.deactivated.store(true, Ordering::Release);
            self.0.changed.notify_one();
        })
    }
}

#[tokio::test]
async fn dropping_the_last_service_owner_revokes_ownership_and_stops_idle_actors() {
    let state = AppState::with_framework_state(Observed::default()).unwrap();
    let observed = state.get::<Observed>().unwrap();
    let service = Arc::new(ResidentService::new(ResidentSettings::default(), state).unwrap());
    let reference = service.of::<Hosted>(ResidentId::new("held").unwrap());
    reference.call(Unit).await.unwrap();
    let ownership = observed.ownership.lock().unwrap().clone().unwrap();
    assert!(!ownership.is_lost());

    drop(reference);
    drop(service);

    assert!(
        ownership.is_lost(),
        "the dropped service still owns its resident"
    );
    tokio::time::timeout(Duration::from_secs(1), observed.changed.notified())
        .await
        .unwrap();
    assert!(observed.deactivated.load(Ordering::Acquire));
}

#[test]
fn runtime_drop_releases_an_active_actor_while_the_service_is_still_held() {
    let state = AppState::with_framework_state(Observed::default()).unwrap();
    let observed = state.get::<Observed>().unwrap();
    let service = Arc::new(ResidentService::new(ResidentSettings::default(), state).unwrap());
    let reference = service.of::<Hosted>(ResidentId::new("runtime-drop").unwrap());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(reference.call(Unit)).unwrap();
    let ownership = observed.ownership.lock().unwrap().clone().unwrap();
    assert_eq!(service.active(), 1);

    drop(runtime);

    assert!(
        ownership.is_lost(),
        "a cancelled actor retained ownership in its slot"
    );
    assert_eq!(
        service.active(),
        0,
        "a cancelled actor retained its capacity"
    );
}

#[test]
fn runtime_drop_releases_an_actor_cancelled_before_its_first_poll() {
    let state = AppState::with_framework_state(Observed::default()).unwrap();
    let observed = state.get::<Observed>().unwrap();
    let service = Arc::new(ResidentService::new(ResidentSettings::default(), state).unwrap());
    let reference = service.of::<Hosted>(ResidentId::new("not-polled").unwrap());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(reference.notify(Unit)).unwrap();
    assert_eq!(service.active(), 1);
    assert!(observed.ownership.lock().unwrap().is_none());

    drop(runtime);

    assert_eq!(
        service.active(),
        0,
        "an unpolled actor retained its capacity"
    );
}
