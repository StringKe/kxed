use super::super::FaultStore;
use super::{first_rejection, probe};
use crate::service_support::{Host, Probe, ProbeState, settings, until};
use crate::support::DatabaseFixture;
use kxed_core::plugin::PluginManager;
use kxed_runtime::task::{TaskPlugin, TaskService, TaskSubmitError};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

#[derive(Clone, Default)]
struct Warnings(Arc<std::sync::Mutex<Vec<BTreeMap<String, String>>>>);

#[derive(Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for Warnings {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == Level::WARN
            && metadata.target().starts_with("kxed_runtime::task::durable")
    }

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        self.0.lock().unwrap().push(fields.0);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// 领取失败的原因与超出控制超时的领取均写入告警日志。
#[tokio::test]
async fn failed_and_overdue_claims_are_logged_with_their_cause() {
    let warnings = Warnings::default();
    let _scope = tracing::subscriber::set_default(warnings.clone());
    kxed_core::testing::pin_callsite_interest();
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let config = settings();
    let host = Host::with_settings(store.clone(), 1, config.clone()).await;
    host.service
        .submit(probe(false))
        .max_result(128)
        .await
        .unwrap();
    store.fail_claims.store(1, Ordering::Release);
    let logged = |message: &str| {
        let warnings = warnings.0.lock().unwrap();
        warnings
            .iter()
            .find(|fields| fields["message"] == message)
            .cloned()
    };
    let failed = "durable Task claim failed; this lane retries after the storage backoff";
    until(|| logged(failed).is_some()).await;
    assert_eq!(
        logged(failed).unwrap()["error"],
        "task storage is unavailable"
    );
    store.slow_claim_ms.store(
        config.control_timeout().as_millis() as u64 * 3,
        Ordering::Release,
    );
    host.service
        .submit(probe(false))
        .max_result(128)
        .await
        .unwrap();
    let overdue = "Task store claim exceeded the control timeout; its leases are released and the claim counts as Unavailable";
    until(|| logged(overdue).is_some()).await;
    store.slow_claim_ms.store(0, Ordering::Release);
    assert_eq!(host.service.shutdown().await, Ok(()));
}

async fn plugin_failures(store: Arc<FaultStore>, fault: &AtomicBool) -> Vec<String> {
    let mut manager = PluginManager::new();
    manager.provide(ProbeState::new(1)).unwrap();
    manager
        .register(TaskPlugin::new(settings()).with_storage(store.clone()))
        .unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    service.register_normal::<Probe>().unwrap();
    manager.ready().await.unwrap();
    fault.store(true, Ordering::Release);
    assert_eq!(first_rejection(&service).await, TaskSubmitError::Closed);
    let readiness = manager.readiness();
    until(|| !readiness.failures().is_empty()).await;
    let failures = readiness
        .failures()
        .into_iter()
        .flat_map(|(_, failures)| failures)
        .collect();
    let _ = manager.shutdown().await;
    failures
}

#[tokio::test]
async fn plugin_health_names_the_storage_error_that_stopped_the_dispatcher() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    assert_eq!(
        plugin_failures(store.clone(), &store.corrupt_claim).await,
        [
            "task scheduler-supervisor: Task storage dispatcher stopped on a non-transient storage error: task storage record format is unsupported or corrupt"
        ]
    );
}

#[tokio::test]
async fn plugin_health_reports_a_panicked_dispatcher_as_a_panic() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    assert_eq!(
        plugin_failures(store.clone(), &store.panic_claim).await,
        ["task scheduler-supervisor: Task storage dispatcher panicked"]
    );
}
