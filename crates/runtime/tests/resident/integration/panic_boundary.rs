use kxed_core::plugin::AppState;
use kxed_core::AppCtxAccess as _;
use kxed_runtime::resident::{
    DeactivateReason, OwnershipToken, Resident, ResidentCallError, ResidentCtx, ResidentId,
    ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::support::wait_until;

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
    const NAME: &'static str = "kxed.resident.tests.callback-construction";
    const KEY: u64 = 41_400 + PHASE as u64;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;
    const TICK_INTERVAL: Duration = if PHASE == 2 {
        Duration::from_millis(10)
    } else {
        Duration::ZERO
    };

    fn activate(ctx: &ResidentCtx) -> impl Future<Output = Result<Self, Unit>> + Send {
        let observed = ctx.state::<Observed>().unwrap();
        observed.activations.fetch_add(1, Ordering::AcqRel);
        observed.tokens.lock().unwrap().push(ctx.ownership());
        if PHASE == 0 {
            observed.panic_once();
        }
        async move { Ok(Self(observed)) }
    }

    fn handle(
        &mut self,
        _call: Unit,
        _ctx: &ResidentCtx,
    ) -> impl Future<Output = Result<Unit, Unit>> + Send {
        if PHASE == 1 {
            self.0.panic_once();
        }
        async { Ok(Unit) }
    }

    fn tick(&mut self, _ctx: &ResidentCtx) -> impl Future<Output = Result<(), Unit>> + Send {
        if PHASE == 2 {
            self.0.panic_once();
        }
        async { Ok(()) }
    }

    fn deactivate(
        &mut self,
        _reason: DeactivateReason,
        _ctx: &ResidentCtx,
    ) -> impl Future<Output = ()> + Send {
        if PHASE == 3 {
            self.0.panic_once();
        }
        async {}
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
    let service = Arc::new(ResidentService::new(ResidentSettings::default(), state).unwrap());
    (service, observed)
}

#[tokio::test]
async fn activation_construction_panic_releases_the_slot_and_ownership() {
    let (service, observed) = service();
    let resident = service.resident::<Hooks<0>>(ResidentId::new("entity").unwrap());
    assert_eq!(resident.call(Unit).await, Err(ResidentCallError::Panic));
    assert!(service.wait_drained(kxed_core::testing::EVENT_LIMIT).await);
    assert!(observed.tokens.lock().unwrap()[0].is_lost());
    assert_eq!(service.metrics_snapshot().activate_panic, 1);

    assert_eq!(resident.call(Unit).await, Ok(Unit));
    assert_eq!(observed.activations.load(Ordering::Acquire), 2);
    service.drain();
    assert!(service.wait_drained(kxed_core::testing::EVENT_LIMIT).await);
}

#[tokio::test]
async fn handler_construction_panic_does_not_leave_an_unreachable_actor() {
    let (service, _) = service();
    let resident = service.resident::<Hooks<1>>(ResidentId::new("entity").unwrap());
    assert_eq!(resident.call(Unit).await, Err(ResidentCallError::Panic));
    assert_eq!(service.metrics_snapshot().call_panic, 1);
    assert_eq!(resident.call(Unit).await, Ok(Unit));
    service.drain();
    assert!(service.wait_drained(kxed_core::testing::EVENT_LIMIT).await);
}

#[tokio::test]
async fn tick_construction_panic_is_observed_and_later_calls_still_work() {
    let (service, _) = service();
    let resident = service.resident::<Hooks<2>>(ResidentId::new("entity").unwrap());
    assert_eq!(resident.call(Unit).await, Ok(Unit));
    wait_until(
        || service.metrics_snapshot().tick_error_total == 1,
        "tick error counted",
    )
    .await;
    assert_eq!(resident.call(Unit).await, Ok(Unit));
    service.drain();
    assert!(service.wait_drained(kxed_core::testing::EVENT_LIMIT).await);
}

#[tokio::test]
async fn deactivation_construction_panic_is_observed_and_allows_reactivation() {
    let (service, observed) = service();
    let resident = service.resident::<Hooks<3>>(ResidentId::new("entity").unwrap());
    assert_eq!(resident.call(Unit).await, Ok(Unit));
    assert_eq!(resident.stop().await, Ok(true));
    assert!(service.wait_drained(kxed_core::testing::EVENT_LIMIT).await);
    assert_eq!(service.metrics_snapshot().deactivate_panic_total, 1);
    assert!(observed.tokens.lock().unwrap()[0].is_lost());

    assert_eq!(resident.call(Unit).await, Ok(Unit));
    assert_eq!(observed.activations.load(Ordering::Acquire), 2);
    service.drain();
    assert!(service.wait_drained(kxed_core::testing::EVENT_LIMIT).await);
}
