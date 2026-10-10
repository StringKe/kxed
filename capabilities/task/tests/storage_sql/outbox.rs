use super::service_support::{settings, settled, Probe, ProbeState};
use super::support::{connect, DatabaseFixture};
use kxed_core::plugin::PluginManager;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use kxed_task::storage::{TaskStore, TaskStoreError};
use kxed_task::{
    CancellationToken, TaskOptionsError, TaskOutcome, TaskService, TaskSettings, TaskSubmitError,
};
use sea_orm::{ConnectionTrait, TransactionTrait};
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
    let transaction = fixture.database.begin().await.unwrap();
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

#[tokio::test]
async fn a_transaction_on_another_database_is_a_settled_wrong_database_error() {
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
    for key in [None, Some("wrong-database")] {
        let transaction = business.begin().await.unwrap();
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
        assert_eq!(
            error,
            TaskSubmitError::Storage(TaskStoreError::TransactionWrongDatabase),
            "{key:?}"
        );
        assert_eq!(error.class(), FailureClass::Settled, "{key:?}");
        let response = AppErr::from(error);
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(response.code(), Some("task_transaction_wrong_database"));
    }
    host.service.shutdown().await.unwrap();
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
    let transaction = database.begin().await.unwrap();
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
    let transaction = fixture.database.begin().await.unwrap();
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
    let transaction = fixture.database.begin().await.unwrap();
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
