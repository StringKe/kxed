use super::service_support::{settings, settled, Probe, ProbeState};
use super::support::{connect, row_lock_fixture, DatabaseFixture};
use kxed_core::audit::ActorIdKind;
use kxed_core::plugin::PluginManager;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use kxed_task::storage::{BeginWrite, SqlTaskStore, TaskStore, TaskStoreError};
use kxed_task::{
    CancellationToken, TaskOptionsError, TaskOutcome, TaskService, TaskSettings, TaskSubmitError,
};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend};
use std::sync::Arc;

struct Outbox {
    service: TaskService,
    state: Arc<ProbeState>,
    _manager: PluginManager,
}

async fn outbox(fixture: &DatabaseFixture) -> Outbox {
    let mut manager = PluginManager::new();
    let state = manager.provide(ProbeState::new(1)).unwrap();
    let service =
        TaskService::with_sql_storage(settings(), manager.app_state(), fixture.store.clone())
            .await
            .unwrap();
    service.register_normal::<Probe>().unwrap();
    Outbox {
        service,
        state,
        _manager: manager,
    }
}

fn probe() -> Probe {
    Probe {
        wait: false,
        failures: 0,
    }
}

#[tokio::test]
async fn a_rolled_back_transaction_leaves_no_task_behind() {
    let fixture = DatabaseFixture::new().await;
    let host = outbox(&fixture).await;
    let transaction = fixture.database.begin_write().await.unwrap();
    let handle = host
        .service
        .submit(probe())
        .max_result(128)
        .within(&transaction)
        .await
        .unwrap();
    transaction.rollback().await.unwrap();
    assert!(fixture.store.get(handle.id()).await.unwrap().is_none());
    // 回滚后接纳的见证任务跑完，说明领取已经扫过存储；被回滚的记录若存在，attempts 会多一条。
    let witness = host.service.submit(probe()).max_result(128).await.unwrap();
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&witness))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert_eq!(*host.state.attempts.lock().unwrap(), vec![0]);
    host.service.shutdown().await.unwrap();
}

/// 带与不带幂等键各提交一次：前者先在调用方事务里读回已有行，后者直接插入，两条语句都要判为异库。
async fn submit_within(host: &Outbox, business: &DatabaseConnection) -> Vec<TaskSubmitError> {
    let mut errors = Vec::new();
    for key in [None, Some("wrong-database")] {
        let transaction = business.begin_write().await.unwrap();
        let submit = host.service.submit(probe()).max_result(128);
        let submit = match key {
            Some(key) => submit.key(key),
            None => submit,
        };
        let result = submit.within(&transaction).await;
        transaction.rollback().await.unwrap();
        let Err(error) = result else {
            panic!("{key:?}: a transaction on another database was admitted");
        };
        errors.push(error);
    }
    errors
}

fn assert_wrong_database(errors: Vec<TaskSubmitError>) {
    assert_eq!(errors.len(), 2);
    for error in errors {
        assert_eq!(
            error,
            TaskSubmitError::Storage(TaskStoreError::TransactionWrongDatabase)
        );
        assert_eq!(error.class(), FailureClass::Settled);
        let response = AppErr::from(error);
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(response.code(), Some("task_transaction_wrong_database"));
    }
}

#[tokio::test]
async fn sqlite_a_transaction_on_another_database_is_a_settled_wrong_database_error() {
    let directory = tempfile::tempdir().unwrap();
    let url = |file: &str| {
        format!(
            "sqlite://{}?mode=rwc",
            directory.path().join(file).display()
        )
    };
    let (tasks, business) = (url("tasks.sqlite"), url("business.sqlite"));
    let fixture = DatabaseFixture::at(tasks, directory).await;
    let business = connect(&business).await;
    let host = outbox(&fixture).await;
    assert_wrong_database(submit_within(&host, &business).await);
    // 另一个库里也有 Task 表时插入本会成功，只能靠库身份比较拦下。
    SqlTaskStore::migrate(&business, ActorIdKind::BigInt)
        .await
        .unwrap();
    assert_wrong_database(submit_within(&host, &business).await);
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_second_pool_on_the_task_storage_database_joins_the_transaction() {
    let fixture = DatabaseFixture::new().await;
    let host = outbox(&fixture).await;
    let business = connect(&fixture.url).await;
    let transaction = business.begin_write().await.unwrap();
    let handle = host
        .service
        .submit(probe())
        .max_result(128)
        .within(&transaction)
        .await
        .unwrap();
    transaction.commit().await.unwrap();
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&handle))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    host.service.shutdown().await.unwrap();
}

/// 同一服务器上的临时库；用例中途 panic 也会删掉它，Drop 不能 await，所以另起线程与 runtime 执行 DROP。
struct SiblingDatabase {
    name: String,
    url: String,
    admin: String,
}

impl SiblingDatabase {
    async fn create(fixture: &DatabaseFixture) -> Self {
        let name = format!("kxed_task_wrong_db_{}", uuid::Uuid::new_v4().simple());
        fixture
            .database
            .execute_unprepared(&format!("CREATE DATABASE {name}"))
            .await
            .unwrap();
        Self {
            url: sibling_url(&fixture.url, &name),
            admin: fixture.url.clone(),
            name,
        }
    }
}

impl Drop for SiblingDatabase {
    fn drop(&mut self) {
        let (admin, name) = (self.admin.clone(), self.name.clone());
        let dropped = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let drop_database = async {
                let database = connect(&admin).await;
                // PostgreSQL 的后端进程在连接池关闭后才退出，`FORCE` 免得 DROP 撞上尚未退出的会话。
                let force = match database.get_database_backend() {
                    DbBackend::Postgres => " WITH (FORCE)",
                    _ => "",
                };
                let sql = format!("DROP DATABASE IF EXISTS {name}{force}");
                database.execute_unprepared(&sql).await.is_ok()
            };
            runtime.block_on(async {
                tokio::time::timeout(kxed_core::testing::STORAGE_SETTLE, drop_database)
                    .await
                    .unwrap_or(false)
            })
        })
        .join();
        let dropped = matches!(dropped, Ok(true));
        if std::thread::panicking() {
            if !dropped {
                eprintln!("could not drop the temporary database {}", self.name);
            }
        } else {
            assert!(dropped, "drop the temporary database {}", self.name);
        }
    }
}

/// 把 URL 的库名换成同一服务器上的另一个库，凭据、主机与查询参数不变。
fn sibling_url(url: &str, database: &str) -> String {
    let authority = url.find("://").unwrap() + 3;
    let start = authority + url[authority..].find('/').unwrap() + 1;
    let end = url[start..].find('?').map_or(url.len(), |end| start + end);
    format!("{}{database}{}", &url[..start], &url[end..])
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_DATABASE_URL (PostgreSQL, MySQL or TiDB)"]
async fn a_transaction_on_another_database_of_the_same_server_is_a_settled_wrong_database_error() {
    let fixture = row_lock_fixture().await;
    let sibling = SiblingDatabase::create(&fixture).await;
    let business = connect(&sibling.url).await;
    let host = outbox(&fixture).await;
    let missing = submit_within(&host, &business).await;
    // 另一个库里也有 Task 表时插入本会成功，只能靠库身份比较拦下。
    SqlTaskStore::migrate(&business, ActorIdKind::BigInt)
        .await
        .unwrap();
    let migrated = submit_within(&host, &business).await;
    host.service.shutdown().await.unwrap();
    business.close().await.unwrap();
    drop(sibling);
    assert_wrong_database(missing);
    assert_wrong_database(migrated);
}

#[tokio::test]
async fn a_committed_transaction_runs_the_task_once_with_the_business_write() {
    let fixture = DatabaseFixture::new().await;
    let host = outbox(&fixture).await;
    let database = &fixture.database;
    database
        .execute_unprepared(
            "CREATE TABLE IF NOT EXISTS kxed_test_outbox (id VARCHAR(64) NOT NULL PRIMARY KEY)",
        )
        .await
        .unwrap();
    let transaction = database.begin_write().await.unwrap();
    let keyed = || {
        host.service
            .submit(probe())
            .max_result(128)
            .key("outbox-order")
            .within(&transaction)
    };
    let handle = keyed().await.unwrap();
    let again = keyed().await.unwrap();
    assert_eq!(again.id(), handle.id());
    let insert = format!(
        "INSERT INTO kxed_test_outbox (id) VALUES ('{}')",
        handle.id()
    );
    transaction.execute_unprepared(&insert).await.unwrap();
    transaction.commit().await.unwrap();
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&handle))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert_eq!(*host.state.attempts.lock().unwrap(), vec![0]);
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn transaction_submission_rejects_memory_storage_and_linked_cancellation() {
    let fixture = DatabaseFixture::new().await;
    let memory = TaskService::new(TaskSettings::default()).unwrap();
    memory.register_normal::<Probe>().unwrap();
    let transaction = fixture.database.begin_write().await.unwrap();
    let result = memory
        .submit(probe())
        .max_result(128)
        .within(&transaction)
        .await;
    assert!(matches!(
        result,
        Err(TaskSubmitError::TransactionUnsupported)
    ));
    transaction.rollback().await.unwrap();
    memory.shutdown().await.unwrap();

    let host = outbox(&fixture).await;
    let transaction = fixture.database.begin_write().await.unwrap();
    let result = host
        .service
        .submit(probe())
        .max_result(128)
        .cancellation(CancellationToken::new())
        .within(&transaction)
        .await;
    assert!(matches!(
        result,
        Err(TaskSubmitError::InvalidOptions(
            TaskOptionsError::TransactionLinkedCancellation
        ))
    ));
    transaction.rollback().await.unwrap();
    host.service.shutdown().await.unwrap();
}
