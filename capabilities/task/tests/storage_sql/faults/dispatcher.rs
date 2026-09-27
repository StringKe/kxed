use super::super::cron_service::{every_second, wait_occurrences};
use super::super::service_support::{options, settings, settled, until, Host, Probe, ProbeState};
use super::super::support::DatabaseFixture;
use super::FaultStore;
use kxed_core::plugin::PluginManager;
use kxed_task::{
    InstanceTrigger, TaskControlError, TaskOutcome, TaskPlugin, TaskService, TaskSubmitError,
};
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

fn probe(wait: bool) -> Probe {
    Probe { wait, failures: 0 }
}

/// 扫描损坏定位不到单条计划，只暂停本机 Cron 一个租期；普通领取照常，扫描恢复后 Cron 继续触发。
#[tokio::test]
async fn a_corrupt_cron_scan_pauses_cron_without_stopping_task_claims() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = Host::new(store.clone(), 1).await;
    store.corrupt_cron_scan.store(true, Ordering::Release);
    let healthy = "kxed_task_storage_errors_total{operation=\"cron\"} 0\n";
    until(|| !host.service.render_metrics().contains(healthy)).await;
    let task = host
        .service
        .submit(probe(false), InstanceTrigger::Now, options())
        .await
        .unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    let cron = host
        .service
        .schedule_cron(probe(false), every_second(), options())
        .await
        .unwrap();
    store.corrupt_cron_scan.store(false, Ordering::Release);
    assert!(!wait_occurrences(&cron, 1).await.is_empty());
    cron.cancel().await.unwrap();
    assert_eq!(host.service.shutdown().await, Ok(()));
}

/// 第三方 store 返回超过 `limit` 的行：多出的租约立即释放，执行槽计数不越过容量，所有任务最终各执行一次。
#[tokio::test]
async fn claim_rows_beyond_the_limit_are_released_instead_of_overfilling_the_lane() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut single = settings();
    single.running_concurrency = 1;
    single.graph_per_root_in_flight = 1;
    let host = Host::with_settings(store.clone(), 1, single).await;
    let blocker = host
        .service
        .submit(probe(true), InstanceTrigger::Now, options())
        .await
        .unwrap();
    until(|| host.state.attempts.lock().unwrap().len() == 1).await;
    let mut queued = Vec::new();
    for _ in 0..3 {
        queued.push(
            host.service
                .submit(probe(false), InstanceTrigger::Now, options())
                .await
                .unwrap(),
        );
    }
    store.claim_overshoot.store(2, Ordering::Release);
    host.state.gate.add_permits(1);
    for handle in std::iter::once(&blocker).chain(&queued) {
        let outcome = tokio::time::timeout(Duration::from_secs(10), settled(handle))
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(outcome.as_ref(), TaskOutcome::Succeeded((1, _))));
    }
    assert_eq!(host.state.attempts.lock().unwrap().len(), 4);
    assert!(!host
        .service
        .render_metrics()
        .contains("kxed_task_storage_errors_total{operation=\"claim\"} 0\n"));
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
