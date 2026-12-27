mod exhaustive;
mod fanout;
mod lease;
#[cfg(feature = "state-machine-sqlite")]
mod sqlite;
mod steps;
mod takeover;

use super::definition::{FlowDefinition, StepDone, StepFailure};
use super::runner::Flow;
use crate::state_machine::{MemoryStateMachineStore, StateMachineHandle};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

pub(super) const RETRY_DELAY: Duration = Duration::from_millis(1);
pub(super) const LEASE: Duration = Duration::from_secs(20);
pub(super) const SHORT_LEASE: Duration = Duration::from_millis(30);
pub(super) const SLOW_STEP: Duration = Duration::from_millis(120);

#[derive(Clone)]
pub(super) struct TestClock(Arc<AtomicI64>);

impl TestClock {
    pub(super) fn new() -> Self {
        Self(Arc::new(AtomicI64::new(1_000_000)))
    }

    pub(super) fn reader(&self) -> Arc<dyn Fn() -> i64 + Send + Sync> {
        let clock = Arc::clone(&self.0);
        Arc::new(move || clock.load(Ordering::SeqCst))
    }

    pub(super) fn advance(&self, ms: i64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

pub(super) fn handle() -> StateMachineHandle {
    StateMachineHandle::new(
        Arc::new(MemoryStateMachineStore::new(256)),
        Duration::from_secs(5),
    )
}

pub(super) fn flow(definition: FlowDefinition, clock: &TestClock) -> Flow {
    flow_on(&handle(), definition, clock)
}

pub(super) fn flow_on(
    handle: &StateMachineHandle,
    definition: FlowDefinition,
    clock: &TestClock,
) -> Flow {
    Flow::with_clock(handle, definition, clock.reader()).expect("valid flow")
}

pub(super) fn ok(output: Value) -> Result<StepDone, StepFailure> {
    Ok(StepDone::new(output))
}
