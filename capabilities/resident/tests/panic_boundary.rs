use kxed_core::plugin::AppState;
use kxed_resident::{
    DeactivateReason, OwnershipToken, Resident, ResidentCallError, ResidentCtx, ResidentFuture,
    ResidentId, ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

struct Hooks<const PHASE: u8>(Arc<Observed>);

struct Observed {
    armed: AtomicBool,
    activations: AtomicUsize,
    tokens: Mutex<Vec<OwnershipToken>>,
}

impl Observed {
    fn panic_once(&self) {
        if self.armed.swap(false, Ordering::AcqRel) {
            panic!("resident callback panicked before returning its future");
        }
    }
}

impl<const PHASE: u8> Resident for Hooks<PHASE> {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.callback-construction";
    const KIND: u16 = 41_400 + PHASE as u16;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;
    const TICK_INTERVAL: Duration = if PHASE == 2 {
        Duration::from_millis(10)
    } else {
        Duration::ZERO
    };

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        let observed = ctx.state::<Observed>().unwrap();
        observed.activations.fetch_add(1, Ordering::AcqRel);
        observed.tokens.lock().unwrap().push(ctx.ownership());
        if PHASE == 0 {
            observed.panic_once();
        }
        Box::pin(async move { Ok(Self(observed)) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        if PHASE == 1 {
            self.0.panic_once();
        }
        Box::pin(async { Ok(Unit) })
    }

    fn tick<'a>(&'a mut self, _ctx: &'a ResidentCtx) -> ResidentFuture<'a, Result<(), Unit>> {
        if PHASE == 2 {
            self.0.panic_once();
        }
        Box::pin(async { Ok(()) })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        if PHASE == 3 {
            self.0.panic_once();
        }
        Box::pin(async {})
    }
}

fn service() -> (Arc<ResidentService>, Arc<Observed>) {
    let state = AppState::with_framework_state(Observed {
        armed: AtomicBool::new(true),
        activations: AtomicUsize::new(0),
        tokens: Mutex::new(Vec::new()),
    })
    .unwrap();
    let observed = state.get::<Observed>().unwrap();
    let service = Arc::new(ResidentService::new(ResidentSettings::default(), state));
    (service, observed)
}

async fn wait_for(mut predicate: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while !predicate() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("resident callback did not reach the expected outcome");
}

#[tokio::test]
async fn activation_construction_panic_releases_the_slot_and_ownership() {
    let (service, observed) = service();
    let resident = service.of::<Hooks<0>>(ResidentId::new("entity").unwrap());
    assert_eq!(resident.call(Unit).await, Err(ResidentCallError::Panic));
    assert!(service.wait_drained(Duration::from_secs(2)).await);
    assert!(observed.tokens.lock().unwrap()[0].is_lost());
    assert_eq!(service.metrics_snapshot().activate_panic, 1);

    assert_eq!(resident.call(Unit).await, Ok(Unit));
    assert_eq!(observed.activations.load(Ordering::Acquire), 2);
    service.drain();
    assert!(service.wait_drained(Duration::from_secs(2)).await);
}

#[tokio::test]
async fn handler_construction_panic_does_not_leave_an_unreachable_actor() {
    let (service, _) = service();
    let resident = service.of::<Hooks<1>>(ResidentId::new("entity").unwrap());
    assert_eq!(resident.call(Unit).await, Err(ResidentCallError::Panic));
    assert_eq!(service.metrics_snapshot().call_panic, 1);
    assert_eq!(resident.call(Unit).await, Ok(Unit));
    service.drain();
    assert!(service.wait_drained(Duration::from_secs(2)).await);
}

#[tokio::test]
async fn tick_construction_panic_is_observed_and_later_calls_still_work() {
    let (service, _) = service();
    let resident = service.of::<Hooks<2>>(ResidentId::new("entity").unwrap());
    assert_eq!(resident.call(Unit).await, Ok(Unit));
    wait_for(|| service.metrics_snapshot().tick_error_total == 1).await;
    assert_eq!(resident.call(Unit).await, Ok(Unit));
    service.drain();
    assert!(service.wait_drained(Duration::from_secs(2)).await);
}

#[tokio::test]
async fn deactivation_construction_panic_is_observed_and_allows_reactivation() {
    let (service, observed) = service();
    let resident = service.of::<Hooks<3>>(ResidentId::new("entity").unwrap());
    assert_eq!(resident.call(Unit).await, Ok(Unit));
    assert_eq!(resident.stop().await, Ok(true));
    assert!(service.wait_drained(Duration::from_secs(2)).await);
    assert_eq!(service.metrics_snapshot().deactivate_panic, 1);
    assert!(observed.tokens.lock().unwrap()[0].is_lost());

    assert_eq!(resident.call(Unit).await, Ok(Unit));
    assert_eq!(observed.activations.load(Ordering::Acquire), 2);
    service.drain();
    assert!(service.wait_drained(Duration::from_secs(2)).await);
}
