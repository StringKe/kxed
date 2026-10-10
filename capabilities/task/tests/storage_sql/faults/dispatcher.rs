use super::super::cron_service::{every_second, wait_occurrences};
use super::super::service_support::{settings, settled, until, Host, Probe, ProbeState};
use super::super::support::DatabaseFixture;
use super::FaultStore;
use kxed_core::plugin::PluginManager;
use kxed_task::{TaskControlError, TaskOutcome, TaskPlugin, TaskService, TaskSubmitError};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

async fn first_rejection(service: &TaskService) -> TaskSubmitError {
    let probe = || Probe {
        wait: false,
        failures: 0,
    };
    let rejection = async {
        loop {
            match service.submit(probe()).max_result(128).await {
                Ok(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                Err(error) => return error,
            }
        }
    };
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, rejection)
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

/// dispatcher 因非暂时错误停止时放弃本机在途执行，并发交还它们的租约，其他进程不必等 30 秒租期。
#[tokio::test]
async fn a_stopped_dispatcher_releases_the_leases_of_its_running_tasks_concurrently() {
    use kxed_task::storage::TaskStore;
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.slow_release_millis.store(200, Ordering::Release);
    let mut config = settings();
    config.storage_lease_duration = Duration::from_secs(30);
    // 每次交还受 control_deadline 约束：400ms 减去人为的 200ms 延迟，在并行负载下的真实库上会超时而留下租约。
    config.control_deadline = Some(config.storage_lease_duration / 3);
    let host = Host::with_settings(store.clone(), 1, config).await;
    let mut tasks = Vec::new();
    for _ in 0..3 {
        tasks.push(
            host.service
                .submit(probe(true))
                .max_result(128)
                .await
                .unwrap(),
        );
    }
    until(|| host.state.attempts.lock().unwrap().len() == 3).await;
    store.corrupt_claim.store(true, Ordering::Release);
    assert_eq!(
        first_rejection(&host.service).await,
        TaskSubmitError::Closed
    );
    for task in &tasks {
        let record = fixture
            .store
            .inspect(task.id())
            .await
            .unwrap()
            .found()
            .unwrap();
        assert!(!record.status.is_terminal(), "{:?}", record.status);
        assert!(record.lease.is_none(), "the lease outlived the dispatcher");
    }
    assert!(store.max_releases_in_flight.load(Ordering::Acquire) > 1);
    assert_eq!(
        host.service.shutdown().await,
        Err(TaskControlError::OwnerUnavailable)
    );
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
        .submit(probe(false))
        .max_result(128)
        .await
        .unwrap();
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    let cron = host
        .service
        .schedule_cron(every_second(), probe(false))
        .await
        .unwrap();
    store.corrupt_cron_scan.store(false, Ordering::Release);
    assert!(!wait_occurrences(&cron, 1).await.is_empty());
    cron.cancel().await.unwrap();
    assert_eq!(host.service.shutdown().await, Ok(()));
}

/// 排在队头的一条损坏记录只隔离它自己：dispatcher 不停止，其后的任务照常执行，损坏行保持未领取。
#[tokio::test]
async fn a_corrupt_queued_row_is_isolated_while_later_tasks_still_run() {
    use kxed_task::storage::{StoredTaskType, TaskStore};
    use kxed_task::TaskSpec;
    use sea_orm::sea_query::{Expr, ExprTrait, Query};
    use sea_orm::ConnectionTrait;
    let fixture = DatabaseFixture::new().await;
    let mut corrupt = super::super::support::admission();
    corrupt.task_type = StoredTaskType {
        kind: Probe::KEY,
        identity: Probe::IDENTITY.into(),
        version: Probe::VERSION,
    };
    fixture.store.admit(corrupt.clone()).await.unwrap();
    let damage = Query::update()
        .table("kxed_task_records")
        .value("fingerprint", "not-hex")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(corrupt.id.to_string()))
        .to_owned();
    fixture.database.execute(&damage).await.unwrap();
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    for _ in 0..2 {
        let task = host
            .service
            .submit(probe(false))
            .max_result(128)
            .await
            .unwrap();
        let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    }
    let state = Query::select()
        .columns(["state", "owner"])
        .from("kxed_task_records")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(corrupt.id.to_string()))
        .to_owned();
    let row = fixture.database.query_one(&state).await.unwrap().unwrap();
    assert_eq!(row.try_get::<i64>("", "state").unwrap(), 1);
    assert_eq!(row.try_get::<Option<String>>("", "owner").unwrap(), None);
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
        .submit(probe(true))
        .max_result(128)
        .await
        .unwrap();
    until(|| host.state.attempts.lock().unwrap().len() == 1).await;
    let mut queued = Vec::new();
    for _ in 0..3 {
        queued.push(
            host.service
                .submit(probe(false))
                .max_result(128)
                .await
                .unwrap(),
        );
    }
    store.claim_overshoot.store(2, Ordering::Release);
    host.state.gate.add_permits(1);
    for handle in std::iter::once(&blocker).chain(&queued) {
        let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(handle))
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
        *metadata.level() == Level::WARN && metadata.target().starts_with("kxed_task::durable")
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

/// 领取错误只进计数时，多进程压测里一条 claim 存储错误无从定位；失败的原因与超过控制期限都要带进日志。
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
    store.slow_claim_millis.store(
        config.control_deadline().as_millis() as u64 * 3,
        Ordering::Release,
    );
    host.service
        .submit(probe(false))
        .max_result(128)
        .await
        .unwrap();
    let overdue = "Task store claim exceeded the control deadline; its leases are released and the claim counts as Unavailable";
    until(|| logged(overdue).is_some()).await;
    store.slow_claim_millis.store(0, Ordering::Release);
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
