use super::super::service_support::{options, settings, until, Host, Probe, ProbeState};
use super::super::support::DatabaseFixture;
use super::FaultStore;
use kxed_core::plugin::PluginManager;
use kxed_task::{InstanceTrigger, TaskControlError, TaskPlugin, TaskService, TaskSubmitError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

async fn first_rejection(service: &TaskService) -> TaskSubmitError {
    let probe = || Probe {
        wait: false,
        failures: 0,
    };
    let rejection = async {
        loop {
            match service
                .submit(probe(), InstanceTrigger::Now, options())
                .await
            {
                Ok(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                Err(error) => return error,
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), rejection)
        .await
        .unwrap()
}

/// 直接 assembly 没有 supervisor：dispatcher 停止后调用方只能靠错误本身分辨这是永久关闭，而不是可重试的 `Storage(Unavailable)`。
#[tokio::test]
async fn direct_service_rejects_submissions_as_closed_after_the_dispatcher_stops() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = Host::new(store.clone(), 1).await;
    store.corrupt_claim.store(true, Ordering::Release);
    assert_eq!(
        first_rejection(&host.service).await,
        TaskSubmitError::Closed
    );
    assert_eq!(
        host.service.shutdown().await,
        Err(TaskControlError::OwnerUnavailable)
    );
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
        ["task scheduler-supervisor: Task storage dispatcher stopped on a non-transient storage error: task storage record format is unsupported or corrupt"]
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
