use super::service_support::{
    Host, Probe, ProbeState, UNTESTED_LEASE, settings, settled, until_async,
};
use super::support::DatabaseFixture;
use futures_util::FutureExt;
use kxed_core::plugin::{
    AppState, Plugin, PluginDeclaration, PluginManager, PluginResult, PluginRun,
};
use kxed_runtime::task::storage::{CronStore, SqlTaskStore, TaskStore, TaskStoreError};
use kxed_runtime::task::{TaskOutcome, TaskPlugin, TaskService, TaskServiceError, TaskStatus};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

/// 到期余量远超提交与停机耗时：原进程在停机完成前不可能领取到这两条记录。
const DUE_MARGIN: Duration = Duration::from_secs(5);

fn unix_now_ms() -> i64 {
    let since_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    i64::try_from(since_epoch.as_millis()).unwrap()
}

fn configuration() -> kxed_core::ConfigRepository {
    kxed_core::ConfigLoader::testing().load().unwrap()
}

async fn plugin(fixture: &DatabaseFixture) -> TaskPlugin {
    let mut config = settings();
    config.storage_lease_duration = UNTESTED_LEASE;
    TaskPlugin::new(config).with_storage(Arc::new(fixture.reconnect().await))
}

struct FailReadiness;

impl Plugin for FailReadiness {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.after::<TaskPlugin>();
    }

    async fn ready(&mut self, _: PluginRun) -> PluginResult {
        Err("readiness probe".into())
    }
}

/// 记录的 `generation` 每次领取加一，停机前后与未就绪阶段的取值能区分是哪一方领取过。
async fn claims(fixture: &DatabaseFixture, id: kxed_runtime::task::TaskId) -> i64 {
    let query = Query::select()
        .column("generation")
        .from("kxed_task_records")
        .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
        .and_where(Expr::col("id").eq(id.to_string()))
        .to_owned();
    let row = fixture.database.query_one(&query).await.unwrap().unwrap();
    row.try_get::<i64>("", "generation").unwrap()
}

#[tokio::test]
async fn recovery_waits_for_activation_and_readiness_failure_does_not_claim_work() {
    let fixture = DatabaseFixture::new().await;
    let original = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let plan = original
        .service
        .schedule_cron(
            super::cron_service::future_once_in(&fixture, DUE_MARGIN.as_secs() as i64).await,
            Probe {
                wait: false,
                failures: 0,
            },
        )
        .await
        .unwrap();
    let first_due = fixture
        .store
        .get_cron(plan.id())
        .await
        .unwrap()
        .unwrap()
        .next_due_unix_ms
        .unwrap();
    let task = original
        .service
        .submit(Probe {
            wait: false,
            failures: 0,
        })
        .max_result(128)
        .after(DUE_MARGIN)
        .await
        .unwrap();
    let task_due = unix_now_ms() + DUE_MARGIN.as_millis() as i64;
    original.service.shutdown().await.unwrap();
    assert!(
        original.state.attempts.lock().unwrap().is_empty(),
        "the original process ran work before its shutdown"
    );
    assert_eq!(
        claims(&fixture, task.id()).await,
        0,
        "the original process claimed the Task before its shutdown completed"
    );
    let mut manager = PluginManager::new();
    let state = manager.provide(ProbeState::new(2)).unwrap();
    manager.register(Box::pin(plugin(&fixture)).await).unwrap();
    manager.register(FailReadiness).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    service.register_normal::<Probe>().unwrap();
    // Task 的到期时刻由提交方按本机时钟算出写入，领取拿它与存储时钟比较，task_due 因此与存储里的值同源且不早于它。
    // 存储时钟越过两条记录的到期时刻、再过几个领取轮询间隔，未就绪的进程仍不得领取；随后就绪的进程领到同样两条记录。
    let poll = i64::try_from(settings().storage_poll_interval().as_millis()).unwrap();
    let claimable_at = Ord::max(first_due, task_due) + 5 * poll;
    until_async(async || fixture.store.clock_unix_ms().await.unwrap() >= claimable_at).await;
    assert_eq!(
        fixture
            .store
            .get_cron(plan.id())
            .await
            .unwrap()
            .unwrap()
            .next_due_unix_ms,
        Some(first_due)
    );
    assert!(
        plan.occurrences(kxed_runtime::task::CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .is_empty()
    );
    let record = fixture
        .store
        .inspect(task.id())
        .await
        .unwrap()
        .found()
        .unwrap();
    assert_eq!(record.status, TaskStatus::Scheduled);
    assert!(record.lease.is_none());
    assert!(state.attempts.lock().unwrap().is_empty());
    assert_eq!(
        claims(&fixture, task.id()).await,
        0,
        "the process whose readiness failed claimed the Task"
    );
    assert!(manager.ready().await.is_err());
    assert!(
        fixture
            .store
            .inspect(task.id())
            .await
            .unwrap()
            .found()
            .unwrap()
            .lease
            .is_none()
    );
    let mut active = PluginManager::new();
    active.provide(ProbeState::new(3)).unwrap();
    active.register(Box::pin(plugin(&fixture)).await).unwrap();
    active.build().unwrap();
    active.start().await.unwrap();
    let service = active.app_state().require::<TaskService>().unwrap();
    service.register_normal::<Probe>().unwrap();
    active.ready().await.unwrap();
    let result = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((3, 0)));
    let occurrences = super::cron_service::wait_occurrences(&plan, 1).await;
    let result = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        settled(occurrences[0].handle()),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((3, 0)));
    active.shutdown().await.unwrap();
}

#[tokio::test]
async fn storage_health_and_lease_timing_fail_closed_before_starting_execution() {
    let fixture = DatabaseFixture::new().await;
    let mut invalid = settings();
    invalid.control_timeout = Some(invalid.storage_lease_duration);
    assert!(matches!(
        TaskService::with_storage(invalid, Default::default(), Arc::new(fixture.store.clone()))
            .await,
        Err(TaskServiceError::Settings(_))
    ));
    fixture.database.clone().close().await.unwrap();
    let stopped: Arc<dyn TaskStore> = Arc::new(fixture.store.clone());
    assert!(matches!(
        TaskService::with_storage(settings(), Default::default(), stopped.clone()).await,
        Err(TaskServiceError::Storage(_))
    ));
    let mut manager = PluginManager::new();
    manager
        .register(TaskPlugin::new(settings()).with_storage(stopped))
        .unwrap();
    assert!(manager.boot().await.is_err());
    assert!(manager.app_state().get::<TaskService>().is_none());
    let store: SqlTaskStore = fixture.reconnect().await;
    store.health().await.unwrap();
}

#[tokio::test]
async fn plugin_owned_sql_connections_close_on_shutdown_and_readiness_rollback() {
    for fail_ready in [false, true] {
        let fixture = DatabaseFixture::new().await;
        let config = kxed_runtime::task::storage::SqlTaskStoreConfig::default()
            .with_url(fixture.url.clone())
            .with_namespace(fixture.namespace.clone());
        let mut manager = PluginManager::new();
        manager.provide_framework_state(configuration()).unwrap();
        manager.provide(ProbeState::new(1)).unwrap();
        manager
            .register(TaskPlugin::new(settings()).with_sql_storage(config))
            .unwrap();
        if fail_ready {
            manager.register(FailReadiness).unwrap();
        }
        manager.build().unwrap();
        manager.start().await.unwrap();
        let service = manager.app_state().require::<TaskService>().unwrap();
        service.register_normal::<Probe>().unwrap();
        let id = if fail_ready {
            assert!(manager.ready().await.is_err());
            kxed_runtime::task::TaskId::from_bytes([1; 16])
        } else {
            manager.ready().await.unwrap();
            let task = service
                .submit(Probe {
                    wait: false,
                    failures: 0,
                })
                .max_result(128)
                .after(Duration::from_secs(60))
                .await
                .unwrap();
            let id = task.id();
            manager.shutdown().await.unwrap();
            assert_eq!(
                fixture
                    .store
                    .inspect(id)
                    .await
                    .unwrap()
                    .found()
                    .unwrap()
                    .status,
                TaskStatus::Scheduled
            );
            id
        };
        assert!(matches!(
            service.lookup_task::<Probe>(id).await,
            Err(kxed_runtime::task::TaskLookupError::Storage(_))
        ));
        fixture.store.health().await.unwrap();
        fixture.database.close().await.unwrap();
    }
}

const BULK_COLUMNS: &str = "namespace, id, incarnation, format_version, kind, name, version, input, fingerprint, first_due, next_due, state, expires";

/// Task 表格式扫描仅经部分索引读取异格式行；Cron 计划健康检查扫描本 namespace 全部计划（批量行为保留期内的已取消计划）。
#[tokio::test]
async fn owned_and_injected_stores_start_when_the_health_scan_outlasts_the_control_timeout() {
    let fixture = DatabaseFixture::new().await;
    let backend = fixture.database.get_database_backend();
    let rows = match backend {
        DbBackend::Sqlite => {
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000000) SELECT ?, printf('%032x', i), printf('%032x', i), 1, 9, 'bulk', 1, x'00', 'f', 0, NULL, 1, 4102444800000 FROM n"
        }
        DbBackend::Postgres => {
            "SELECT $1, lpad(to_hex(i), 32, '0'), lpad(to_hex(i), 32, '0'), 1, 9, 'bulk', 1, '\\x00'::bytea, 'f', 0, NULL, 1, 4102444800000 FROM generate_series(1, 1000000) AS i"
        }
        other => panic!(
            "bulk rows use SQLite and PostgreSQL row generators, not {other:?}; services rounds runs this case only in the pg round"
        ),
    };
    let bulk = format!("INSERT INTO kxed_cron_schedules ({BULK_COLUMNS}) {rows}");
    fixture
        .database
        .execute_raw(Statement::from_sql_and_values(
            backend,
            bulk,
            [fixture.namespace.clone().into()],
        ))
        .await
        .unwrap();
    let outcome = AssertUnwindSafe(start_past_the_control_timeout(&fixture))
        .catch_unwind()
        .await;
    // SQLite 库随 fixture 的临时目录删除；共享服务器上的表不清理会每轮多出这些行。
    if backend != DbBackend::Sqlite {
        let cleanup = Query::delete()
            .from_table("kxed_cron_schedules")
            .and_where(Expr::col("namespace").eq(fixture.namespace.clone()))
            .to_owned();
        fixture.database.execute(&cleanup).await.unwrap();
    }
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

async fn start_past_the_control_timeout(fixture: &DatabaseFixture) {
    let mut settings = settings();
    settings.control_timeout = Some(Duration::from_millis(10));
    let started = std::time::Instant::now();
    fixture.store.health().await.unwrap();
    assert!(
        started.elapsed() > settings.control_timeout() * 5,
        "the health scan must outlast the control timeout"
    );
    let config = kxed_runtime::task::storage::SqlTaskStoreConfig::default()
        .with_url(fixture.url.clone())
        .with_namespace(fixture.namespace.clone());
    let injected: Arc<dyn TaskStore> = Arc::new(fixture.store.clone());
    for plugin in [
        TaskPlugin::new(settings.clone()).with_sql_storage(config),
        TaskPlugin::new(settings.clone()).with_storage(injected.clone()),
    ] {
        let mut manager = PluginManager::new();
        manager.provide_framework_state(configuration()).unwrap();
        manager.register(plugin).unwrap();
        manager.build().unwrap();
        manager.start().await.unwrap();
        manager.shutdown().await.unwrap();
    }
    let service =
        TaskService::with_storage(settings.clone(), AppState::default(), injected.clone())
            .await
            .unwrap();
    service.shutdown().await.unwrap();

    settings.storage_startup_timeout = settings.control_timeout();
    assert!(matches!(
        TaskService::with_storage(settings, AppState::default(), injected).await,
        Err(TaskServiceError::Storage(TaskStoreError::Unavailable))
    ));
}
